//! Mídia de uma mensagem a partir do bruto que o histórico guarda (a mensagem do protocolo em
//! protobuf): a descrição que o cliente desenha, as menções, o `@todos`, a miniatura, as opções
//! de enquete e o cartão de contato (vCard).
//!
//! O bruto é o `wa::Message` serializado.

use std::collections::HashSet;

use thiserror::Error;
use waproto::protobuf::Message as _;
use waproto::whatsapp as wa;
use waproto::whatsapp::message::PollCreationMessage;
use waproto::whatsapp::message_association::AssociationType;

use zap_api::{CartaoContato, Enquete, Midia, PreviaLink};

/// Menor número de opções de uma enquete.
pub const MINIMO_OPCOES: usize = 2;
/// Maior número de opções de uma enquete.
pub const MAXIMO_OPCOES: usize = 12;

/// Opções de enquete recusadas.
#[derive(Debug, Clone, PartialEq, Eq, Error)]
pub enum ErroEnquete {
    /// Opção vazia ou repetida.
    #[error("as opções da enquete precisam ser preenchidas e diferentes entre si")]
    OpcaoVaziaOuRepetida,
    /// Menos de [`MINIMO_OPCOES`] ou mais de [`MAXIMO_OPCOES`].
    #[error("a enquete precisa de {MINIMO_OPCOES} a {MAXIMO_OPCOES} opções")]
    Quantidade,
}

/// Parte da mensagem que se baixa, para escolher o arquivo do motor.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum TipoBaixavel {
    Imagem,
    Video,
    /// Vídeo redondo (`ptvMessage`).
    VideoRedondo,
    Audio,
    Documento,
    Figurinha,
    /// A imagem grande da prévia de link.
    ImagemLink,
}

/// Descrição da mídia da mensagem, ou `None` quando ela não tem mídia nem prévia de link (e
/// quando o bruto está vazio ou não decodifica).
pub fn descrever(bruto: &[u8]) -> Option<Midia> {
    descrever_mensagem(&decodificar(bruto)?)
}

/// Como [`descrever`], sobre a mensagem já decodificada.
pub fn descrever_mensagem(m: &wa::Message) -> Option<Midia> {
    if let Some(x) = m.contact_message.as_option() {
        return Some(Midia {
            tipo: "contato".to_owned(),
            contatos: vec![cartao(x)],
            ..Midia::default()
        });
    }
    if let Some(x) = m.contacts_array_message.as_option() {
        return Some(Midia {
            tipo: "contato".to_owned(),
            contatos: x.contacts.iter().map(cartao).collect(),
            ..Midia::default()
        });
    }
    if let Some(x) = m.image_message.as_option() {
        return Some(Midia {
            tipo: "imagem".to_owned(),
            mime: texto(&x.mimetype),
            tamanho: x.file_length.unwrap_or_default(),
            largura: x.width.unwrap_or_default(),
            altura: x.height.unwrap_or_default(),
            visualizacao_unica: x.view_once.unwrap_or_default(),
            miniatura: tem_bytes(&x.jpeg_thumbnail),
            baixavel: tem_texto(&x.direct_path),
            ..Midia::default()
        });
    }
    let video = m
        .video_message
        .as_option()
        .map(|x| (x, false))
        .or_else(|| m.ptv_message.as_option().map(|x| (x, true)));
    if let Some((x, redondo)) = video {
        return Some(Midia {
            tipo: "video".to_owned(),
            mime: texto(&x.mimetype),
            tamanho: x.file_length.unwrap_or_default(),
            duracao: x.seconds.unwrap_or_default(),
            largura: x.width.unwrap_or_default(),
            altura: x.height.unwrap_or_default(),
            gif: x.gif_playback.unwrap_or_default(),
            redondo,
            visualizacao_unica: x.view_once.unwrap_or_default(),
            miniatura: tem_bytes(&x.jpeg_thumbnail),
            baixavel: tem_texto(&x.direct_path),
            ..Midia::default()
        });
    }
    if let Some(x) = m.audio_message.as_option() {
        return Some(Midia {
            tipo: "audio".to_owned(),
            mime: texto(&x.mimetype),
            tamanho: x.file_length.unwrap_or_default(),
            duracao: x.seconds.unwrap_or_default(),
            voz: x.ptt.unwrap_or_default(),
            forma_onda: x
                .waveform
                .iter()
                .flatten()
                .map(|&amplitude| i64::from(amplitude))
                .collect(),
            visualizacao_unica: x.view_once.unwrap_or_default(),
            baixavel: tem_texto(&x.direct_path),
            ..Midia::default()
        });
    }
    if let Some(x) = m.document_message.as_option() {
        return Some(Midia {
            tipo: "documento".to_owned(),
            mime: texto(&x.mimetype),
            nome_arquivo: texto(&x.file_name),
            tamanho: x.file_length.unwrap_or_default(),
            paginas: x.page_count.unwrap_or_default(),
            miniatura: tem_bytes(&x.jpeg_thumbnail),
            baixavel: tem_texto(&x.direct_path),
            ..Midia::default()
        });
    }
    if let Some(x) = m.sticker_message.as_option() {
        return Some(Midia {
            tipo: "figurinha".to_owned(),
            mime: texto(&x.mimetype),
            largura: x.width.unwrap_or_default(),
            altura: x.height.unwrap_or_default(),
            animada: x.is_animated.unwrap_or_default(),
            baixavel: tem_texto(&x.direct_path),
            ..Midia::default()
        });
    }
    if let Some(p) = enquete(m) {
        // `selectableOptionsCount` 0 = sem limite (várias respostas); 1 = uma resposta.
        return Some(Midia {
            tipo: "enquete".to_owned(),
            enquete: Some(Enquete {
                pergunta: texto(&p.name),
                opcoes: nomes_das_opcoes(p),
                multipla: p.selectable_options_count.unwrap_or_default() != 1,
            }),
            ..Midia::default()
        });
    }
    let x = m.extended_text_message.as_option()?;
    if !tem_texto(&x.title) && !tem_texto(&x.matched_text) {
        return None;
    }
    let grande = tem_texto(&x.thumbnail_direct_path);
    Some(Midia {
        link: Some(PreviaLink {
            url: texto(&x.matched_text),
            titulo: texto(&x.title),
            descricao: texto(&x.description),
            miniatura: tem_bytes(&x.jpeg_thumbnail),
            largura: grande
                .then_some(x.thumbnail_width)
                .flatten()
                .unwrap_or_default(),
            altura: grande
                .then_some(x.thumbnail_height)
                .flatten()
                .unwrap_or_default(),
        }),
        ..Midia::default()
    })
}

/// JIDs mencionados com `@` no texto ou na legenda (texto, imagem, vídeo ou documento).
pub fn mencoes(bruto: &[u8]) -> Vec<String> {
    decodificar(bruto)
        .map(|m| mencoes_da_mensagem(&m))
        .unwrap_or_default()
}

/// Como [`mencoes`], sobre a mensagem já decodificada.
pub fn mencoes_da_mensagem(m: &wa::Message) -> Vec<String> {
    contextos(m)
        .into_iter()
        .map(|ci| &ci.mentioned_jid)
        .find(|jids| !jids.is_empty())
        .cloned()
        .unwrap_or_default()
}

/// A mensagem usa o `@todos` do WhatsApp (`nonJidMentions`, bit 1).
pub fn menciona_todos(bruto: &[u8]) -> bool {
    decodificar(bruto).is_some_and(|m| menciona_todos_na_mensagem(&m))
}

/// Como [`menciona_todos`], sobre a mensagem já decodificada.
pub fn menciona_todos_na_mensagem(m: &wa::Message) -> bool {
    contextos(m)
        .into_iter()
        .any(|ci| ci.non_jid_mentions.unwrap_or_default() & 1 == 1)
}

/// O id da mensagem que junta as fotos e os vídeos do álbum desta; vazio fora de álbum.
pub fn album_da_mensagem(m: &wa::Message) -> String {
    m.message_context_info
        .as_option()
        .and_then(|c| c.message_association.as_option())
        .filter(|a| a.association_type == Some(AssociationType::MEDIA_ALBUM))
        .and_then(|a| a.parent_message_key.as_option())
        .map(|pai| texto(&pai.id))
        .unwrap_or_default()
}

/// Nomes das opções da enquete guardada no bruto (vazio quando não é enquete).
pub fn opcoes_enquete(bruto: &[u8]) -> Vec<String> {
    decodificar(bruto)
        .as_ref()
        .and_then(enquete)
        .map(nomes_das_opcoes)
        .unwrap_or_default()
}

/// O JPEG pequeno que vem dentro da mensagem (o PNG, na figurinha); vazio quando não há.
pub fn miniatura(bruto: &[u8]) -> Vec<u8> {
    let Some(m) = decodificar(bruto) else {
        return Vec::new();
    };
    let miniatura = if let Some(x) = m.image_message.as_option() {
        &x.jpeg_thumbnail
    } else if let Some(x) = m.video_message.as_option() {
        &x.jpeg_thumbnail
    } else if let Some(x) = m.ptv_message.as_option() {
        &x.jpeg_thumbnail
    } else if let Some(x) = m.document_message.as_option() {
        &x.jpeg_thumbnail
    } else if let Some(x) = m.sticker_message.as_option() {
        &x.png_thumbnail
    } else if let Some(x) = m.extended_text_message.as_option() {
        &x.jpeg_thumbnail
    } else {
        return Vec::new();
    };
    miniatura.clone().unwrap_or_default()
}

/// A parte que se baixa e o nome estável do arquivo em cache (o hash do conteúdo cifrado, em
/// hexadecimal); `None` quando a mensagem não tem mídia baixável.
pub fn parte_baixavel(mensagem: &wa::Message) -> Option<(TipoBaixavel, String)> {
    let m = mensagem;
    let (tipo, hash) = if let Some(x) = m.image_message.as_option() {
        (TipoBaixavel::Imagem, &x.file_enc_sha256)
    } else if let Some(x) = m.video_message.as_option() {
        (TipoBaixavel::Video, &x.file_enc_sha256)
    } else if let Some(x) = m.ptv_message.as_option() {
        (TipoBaixavel::VideoRedondo, &x.file_enc_sha256)
    } else if let Some(x) = m.audio_message.as_option() {
        (TipoBaixavel::Audio, &x.file_enc_sha256)
    } else if let Some(x) = m.document_message.as_option() {
        (TipoBaixavel::Documento, &x.file_enc_sha256)
    } else if let Some(x) = m.sticker_message.as_option() {
        (TipoBaixavel::Figurinha, &x.file_enc_sha256)
    } else {
        let x = m
            .extended_text_message
            .as_option()
            .filter(|x| tem_texto(&x.thumbnail_direct_path))?;
        (TipoBaixavel::ImagemLink, &x.thumbnail_enc_sha256)
    };
    Some((tipo, hexadecimal(hash.as_deref().unwrap_or_default())))
}

/// Confere as opções de uma enquete: tira os espaços das pontas, recusa opção vazia ou
/// repetida e exige de [`MINIMO_OPCOES`] a [`MAXIMO_OPCOES`].
///
/// # Errors
///
/// [`ErroEnquete::OpcaoVaziaOuRepetida`] e [`ErroEnquete::Quantidade`].
pub fn validar_opcoes(opcoes: &[String]) -> Result<Vec<String>, ErroEnquete> {
    let mut vistas: HashSet<&str> = HashSet::with_capacity(opcoes.len());
    let mut limpas: Vec<String> = Vec::with_capacity(opcoes.len());
    for opcao in opcoes {
        let opcao = opcao.trim();
        if opcao.is_empty() || !vistas.insert(opcao) {
            return Err(ErroEnquete::OpcaoVaziaOuRepetida);
        }
        limpas.push(opcao.to_owned());
    }
    if (MINIMO_OPCOES..=MAXIMO_OPCOES).contains(&limpas.len()) {
        Ok(limpas)
    } else {
        Err(ErroEnquete::Quantidade)
    }
}

/// Decodifica o bruto; vazio ou inválido não é mensagem.
/// A mensagem do bruto gravado; `None` quando ele está vazio ou não decodifica.
pub fn decodificar(bruto: &[u8]) -> Option<wa::Message> {
    if bruto.is_empty() {
        return None;
    }
    wa::Message::decode_from_slice(bruto).ok()
}

/// A criação de enquete em qualquer das versões do protocolo.
fn enquete(m: &wa::Message) -> Option<&PollCreationMessage> {
    m.poll_creation_message
        .as_option()
        .or_else(|| m.poll_creation_message_v2.as_option())
        .or_else(|| m.poll_creation_message_v3.as_option())
        .or_else(|| m.poll_creation_message_v5.as_option())
        .or_else(|| m.poll_creation_message_v6.as_option())
}

fn nomes_das_opcoes(p: &PollCreationMessage) -> Vec<String> {
    p.options.iter().map(|o| texto(&o.option_name)).collect()
}

/// Os contextos que podem trazer menções: texto, imagem, vídeo e documento, nessa ordem.
fn contextos(m: &wa::Message) -> Vec<&wa::ContextInfo> {
    [
        m.extended_text_message
            .as_option()
            .and_then(|x| x.context_info.as_option()),
        m.image_message
            .as_option()
            .and_then(|x| x.context_info.as_option()),
        m.video_message
            .as_option()
            .and_then(|x| x.context_info.as_option()),
        m.document_message
            .as_option()
            .and_then(|x| x.context_info.as_option()),
    ]
    .into_iter()
    .flatten()
    .collect()
}

fn cartao(x: &wa::message::ContactMessage) -> CartaoContato {
    ler_vcard(&texto(&x.display_name), &texto(&x.vcard))
}

/// Nome, número do WhatsApp (`waid`), telefone e se é conta comercial (`X-WA-BIZ-NAME`, que o
/// WhatsApp põe no cartão de empresa). O `waid` vem de terceiros: só um número de 6 a 15 dígitos
/// vira número de WhatsApp.
fn ler_vcard(nome: &str, vcard: &str) -> CartaoContato {
    let mut c = CartaoContato {
        nome: nome.to_owned(),
        ..CartaoContato::default()
    };
    for linha in vcard.replace('\r', "").split('\n') {
        let Some((chave, valor)) = linha.trim().split_once(':') else {
            continue;
        };
        let mut campos = chave.split(';');
        let nome_do_campo = campos.next().unwrap_or_default().to_uppercase();
        match nome_do_campo.as_str() {
            "FN" if c.nome.is_empty() => c.nome = valor.to_owned(),
            "TEL" | "ITEM1.TEL" if c.telefone.is_empty() => {
                c.telefone = valor.to_owned();
                for parametro in campos {
                    if let Some((k, v)) = parametro.split_once('=')
                        && k.eq_ignore_ascii_case("waid")
                        && waid_valido(v)
                    {
                        c.numero = v.to_owned();
                    }
                }
            }
            "X-WA-BIZ-NAME" => c.empresa = true,
            _ => {}
        }
    }
    c
}

/// `^\d{6,15}$`.
fn waid_valido(waid: &str) -> bool {
    (6..=15).contains(&waid.len()) && waid.bytes().all(|b| b.is_ascii_digit())
}

fn texto(campo: &Option<String>) -> String {
    campo.clone().unwrap_or_default()
}

fn tem_texto(campo: &Option<String>) -> bool {
    campo.as_deref().is_some_and(|t| !t.is_empty())
}

fn tem_bytes(campo: &Option<Vec<u8>>) -> bool {
    campo.as_deref().is_some_and(|b| !b.is_empty())
}

/// Os bytes em hexadecimal minúsculo, como nos nomes do cache de mídia.
pub fn hexadecimal(bytes: &[u8]) -> String {
    bytes.iter().map(|b| format!("{b:02x}")).collect()
}

#[cfg(test)]
mod tests {
    use waproto::protobuf::MessageField;
    use waproto::whatsapp::message::{
        AudioMessage, ContactMessage, ContactsArrayMessage, DocumentMessage, ExtendedTextMessage,
        ImageMessage, StickerMessage, VideoMessage, poll_creation_message,
    };

    use super::*;

    fn bruto(m: &wa::Message) -> Vec<u8> {
        m.encode_to_vec()
    }

    fn texto(s: &str) -> Option<String> {
        Some(s.to_owned())
    }

    fn com_imagem(x: ImageMessage) -> wa::Message {
        let mut m = wa::Message::default();
        m.image_message = MessageField::some(x);
        m
    }

    fn com_video(x: VideoMessage, redondo: bool) -> wa::Message {
        let mut m = wa::Message::default();
        if redondo {
            m.ptv_message = MessageField::some(x);
        } else {
            m.video_message = MessageField::some(x);
        }
        m
    }

    fn com_audio(x: AudioMessage) -> wa::Message {
        let mut m = wa::Message::default();
        m.audio_message = MessageField::some(x);
        m
    }

    fn com_documento(x: DocumentMessage) -> wa::Message {
        let mut m = wa::Message::default();
        m.document_message = MessageField::some(x);
        m
    }

    fn com_texto_estendido(x: ExtendedTextMessage) -> wa::Message {
        let mut m = wa::Message::default();
        m.extended_text_message = MessageField::some(x);
        m
    }

    fn contato_vcard(nome: &str, vcard: &str) -> ContactMessage {
        let mut c = ContactMessage::default();
        c.display_name = texto(nome);
        c.vcard = texto(vcard);
        c
    }

    fn opcoes(nomes: &[&str]) -> Vec<poll_creation_message::Option> {
        nomes
            .iter()
            .map(|n| {
                let mut o = poll_creation_message::Option::default();
                o.option_name = texto(n);
                o
            })
            .collect()
    }

    #[test]
    fn forma_de_onda_do_audio_vai_para_a_pagina() {
        let mut a = AudioMessage::default();
        a.ptt = Some(true);
        a.waveform = Some(vec![0, 12, 64, 128, 255]);
        a.direct_path = texto("/v/x");
        let dados = serde_json::to_value(descrever(&bruto(&com_audio(a)))).expect("JSON");
        assert_eq!(
            dados["formaOnda"],
            serde_json::json!([0, 12, 64, 128, 255]),
            "a página deve receber as amplitudes originais como números: {dados}"
        );
    }

    #[test]
    fn descrever_cada_midia() {
        let miniatura = vec![0xff, 0xd8, 1];
        let midia = |tipo: &str| Midia {
            tipo: tipo.to_owned(),
            ..Midia::default()
        };
        let mut casos: Vec<(&str, wa::Message, Midia)> = Vec::new();

        let mut x = ImageMessage::default();
        x.mimetype = texto("image/jpeg");
        x.file_length = Some(52024);
        x.width = Some(540);
        x.height = Some(1170);
        x.jpeg_thumbnail = Some(miniatura.clone());
        x.direct_path = texto("/v/x");
        casos.push((
            "imagem",
            com_imagem(x),
            Midia {
                mime: "image/jpeg".to_owned(),
                tamanho: 52024,
                largura: 540,
                altura: 1170,
                miniatura: true,
                baixavel: true,
                ..midia("imagem")
            },
        ));

        let mut x = ImageMessage::default();
        x.view_once = Some(true);
        x.direct_path = texto("/v/x");
        casos.push((
            "imagem de visualização única",
            com_imagem(x),
            Midia {
                visualizacao_unica: true,
                baixavel: true,
                ..midia("imagem")
            },
        ));

        let mut x = VideoMessage::default();
        x.mimetype = texto("video/mp4");
        x.seconds = Some(18);
        x.direct_path = texto("/v/x");
        casos.push((
            "vídeo",
            com_video(x, false),
            Midia {
                mime: "video/mp4".to_owned(),
                duracao: 18,
                baixavel: true,
                ..midia("video")
            },
        ));

        let mut x = VideoMessage::default();
        x.gif_playback = Some(true);
        x.direct_path = texto("/v/x");
        casos.push((
            "gif",
            com_video(x, false),
            Midia {
                gif: true,
                baixavel: true,
                ..midia("video")
            },
        ));

        let mut x = VideoMessage::default();
        x.seconds = Some(7);
        x.direct_path = texto("/v/x");
        casos.push((
            "vídeo redondo",
            com_video(x, true),
            Midia {
                duracao: 7,
                redondo: true,
                baixavel: true,
                ..midia("video")
            },
        ));

        let mut x = AudioMessage::default();
        x.mimetype = texto("audio/ogg; codecs=opus");
        x.seconds = Some(42);
        x.ptt = Some(true);
        x.direct_path = texto("/v/x");
        casos.push((
            "mensagem de voz",
            com_audio(x),
            Midia {
                mime: "audio/ogg; codecs=opus".to_owned(),
                duracao: 42,
                voz: true,
                baixavel: true,
                ..midia("audio")
            },
        ));

        let mut x = DocumentMessage::default();
        x.mimetype = texto("application/pdf");
        x.file_name = texto("nota.pdf");
        x.page_count = Some(3);
        x.file_length = Some(84000);
        x.direct_path = texto("/v/x");
        casos.push((
            "documento",
            com_documento(x),
            Midia {
                mime: "application/pdf".to_owned(),
                nome_arquivo: "nota.pdf".to_owned(),
                paginas: 3,
                tamanho: 84000,
                baixavel: true,
                ..midia("documento")
            },
        ));

        let mut x = StickerMessage::default();
        x.mimetype = texto("image/webp");
        x.is_animated = Some(true);
        x.direct_path = texto("/v/x");
        let mut m = wa::Message::default();
        m.sticker_message = MessageField::some(x);
        casos.push((
            "figurinha animada",
            m,
            Midia {
                mime: "image/webp".to_owned(),
                animada: true,
                baixavel: true,
                ..midia("figurinha")
            },
        ));

        casos.push((
            "mídia sem caminho não é baixável",
            com_imagem(ImageMessage::default()),
            midia("imagem"),
        ));

        let mut falhas = Vec::new();
        for (nome, mensagem, quer) in casos {
            let veio = descrever(&bruto(&mensagem));
            if veio.as_ref() != Some(&quer) {
                falhas.push(format!("{nome}: veio {veio:?}, queria {quer:?}"));
            }
        }
        assert!(falhas.is_empty(), "{falhas:#?}");
    }

    #[test]
    fn descrever_link() {
        let mut x = ExtendedTextMessage::default();
        x.text = texto("olha https://github.com/x");
        x.matched_text = texto("https://github.com/x");
        x.title = texto("x no GitHub");
        x.description = texto("Repositório");
        x.jpeg_thumbnail = Some(vec![1]);
        let veio = descrever(&bruto(&com_texto_estendido(x)));
        assert_eq!(
            veio,
            Some(Midia {
                link: Some(PreviaLink {
                    url: "https://github.com/x".to_owned(),
                    titulo: "x no GitHub".to_owned(),
                    descricao: "Repositório".to_owned(),
                    miniatura: true,
                    ..PreviaLink::default()
                }),
                ..Midia::default()
            }),
            "prévia de link"
        );
        let mut x = com_imagem_grande();
        x.title = texto("vídeo");
        let link = descrever(&bruto(&com_texto_estendido(x)))
            .and_then(|m| m.link)
            .expect("prévia de link");
        assert_eq!((link.largura, link.altura), (1280, 720), "imagem grande");
        let mut x = ExtendedTextMessage::default();
        x.text = texto("oi");
        let mut citacao = wa::ContextInfo::default();
        citacao.stanza_id = texto("Q");
        x.context_info = MessageField::some(citacao);
        assert_eq!(
            descrever(&bruto(&com_texto_estendido(x))),
            None,
            "texto com citação e sem prévia não tem mídia"
        );
    }

    #[test]
    fn descrever_vazio_ou_quebrado() {
        assert_eq!(descrever(&[]), None, "bruto vazio não tem mídia");
        assert_eq!(
            descrever(&[0xff, 0xff, 0xff]),
            None,
            "bruto corrompido não tem mídia"
        );
    }

    #[test]
    fn miniatura_da_imagem_e_do_link() {
        let mut x = ImageMessage::default();
        x.jpeg_thumbnail = Some(vec![9, 8]);
        assert_eq!(
            miniatura(&bruto(&com_imagem(x))),
            [9, 8],
            "miniatura da imagem"
        );
        let mut x = ExtendedTextMessage::default();
        x.title = texto("t");
        x.jpeg_thumbnail = Some(vec![7]);
        assert_eq!(
            miniatura(&bruto(&com_texto_estendido(x))).len(),
            1,
            "miniatura do link"
        );
        assert!(miniatura(&[]).is_empty(), "sem bruto, sem miniatura");
    }

    /// Prévia de link com a imagem grande no servidor, como a do YouTube.
    fn com_imagem_grande() -> ExtendedTextMessage {
        let mut x = ExtendedTextMessage::default();
        x.matched_text = texto("https://youtu.be/x");
        x.thumbnail_direct_path = texto("/v/mini");
        x.thumbnail_enc_sha256 = Some(vec![0x12, 0xef]);
        x.thumbnail_width = Some(1280);
        x.thumbnail_height = Some(720);
        x
    }

    #[test]
    fn parte_baixavel_do_link_e_a_imagem_grande() {
        let mut x = com_imagem_grande();
        assert_eq!(
            parte_baixavel(&com_texto_estendido(x.clone())),
            Some((TipoBaixavel::ImagemLink, "12ef".to_owned()))
        );
        x.thumbnail_direct_path = None;
        assert_eq!(parte_baixavel(&com_texto_estendido(x)), None);
    }

    #[test]
    fn parte_baixavel_do_documento_e_nada_no_texto() {
        let mut x = DocumentMessage::default();
        x.direct_path = texto("/v/x");
        x.file_enc_sha256 = Some(vec![0xab, 0xcd]);
        let lida = wa::Message::decode_from_slice(&bruto(&com_documento(x))).expect("decodifica");
        assert_eq!(
            parte_baixavel(&lida),
            Some((TipoBaixavel::Documento, "abcd".to_owned()))
        );
        let mut so_texto = wa::Message::default();
        so_texto.conversation = texto("oi");
        assert_eq!(
            parte_baixavel(&so_texto),
            None,
            "texto não tem parte baixável"
        );
    }

    #[test]
    fn descrever_enquete() {
        let mut p = PollCreationMessage::default();
        p.name = texto("Pizza?");
        p.options = opcoes(&["Sim", "Não"]);
        p.selectable_options_count = Some(1);
        let mut m = wa::Message::default();
        m.poll_creation_message_v3 = MessageField::some(p);
        assert_eq!(
            descrever(&bruto(&m)),
            Some(Midia {
                tipo: "enquete".to_owned(),
                enquete: Some(Enquete {
                    pergunta: "Pizza?".to_owned(),
                    opcoes: vec!["Sim".to_owned(), "Não".to_owned()],
                    multipla: false,
                }),
                ..Midia::default()
            }),
            "enquete"
        );
        let mut p = PollCreationMessage::default();
        p.name = texto("x");
        p.options = opcoes(&["Sim", "Não"]);
        let mut m = wa::Message::default();
        m.poll_creation_message = MessageField::some(p);
        let varias = descrever(&bruto(&m)).and_then(|d| d.enquete);
        assert!(
            varias.is_some_and(|e| e.multipla),
            "sem limite de escolhas = várias respostas"
        );
        let mut p = PollCreationMessage::default();
        p.options = opcoes(&["Sim", "Não"]);
        let mut m = wa::Message::default();
        m.poll_creation_message_v3 = MessageField::some(p);
        assert_eq!(opcoes_enquete(&bruto(&m)).len(), 2, "opcoes_enquete");
    }

    #[test]
    fn descrever_contato() {
        let vcard = "BEGIN:VCARD\nVERSION:3.0\nN:;Ana Souza;;;\nFN:Ana Souza\nTEL;type=CELL;type=VOICE;waid=556211110000:+55 62 1111-0000\nEND:VCARD";
        let mut m = wa::Message::default();
        m.contact_message = MessageField::some(contato_vcard("Ana", vcard));
        let i = descrever(&bruto(&m)).expect("contato");
        assert_eq!(i.tipo, "contato");
        assert_eq!(
            i.contatos,
            [CartaoContato {
                nome: "Ana".to_owned(),
                numero: "556211110000".to_owned(),
                telefone: "+55 62 1111-0000".to_owned(),
                empresa: false,
            }],
            "dados do contato"
        );
    }

    #[test]
    fn contato_de_conta_comercial() {
        let vcard = "BEGIN:VCARD\nVERSION:3.0\nN:;Loja;;;\nFN:Loja\nORG:Loja\nTEL;type=CELL;type=VOICE;waid=556233330000:+55 62 3333-0000\nX-WA-BIZ-NAME:Loja\nX-WA-BIZ-DESCRIPTION:Atendimento\nEND:VCARD";
        let mut m = wa::Message::default();
        m.contact_message = MessageField::some(contato_vcard("Loja", vcard));
        let i = descrever(&bruto(&m)).expect("contato");
        assert!(
            i.contatos[0].empresa,
            "X-WA-BIZ-NAME marca a conta comercial"
        );
        assert_eq!(i.contatos[0].numero, "556233330000");
    }

    #[test]
    fn descrever_varios_contatos_e_sem_whatsapp() {
        let sem_wa = "BEGIN:VCARD\r\nVERSION:3.0\r\nFN:Pizzaria\r\nTEL;type=WORK:+55 62 3333-4444\r\nEND:VCARD";
        let mut lista = ContactsArrayMessage::default();
        lista.display_name = texto("2 contatos");
        lista.contacts = vec![
            contato_vcard("Pizzaria", sem_wa),
            contato_vcard(
                "Bia",
                "BEGIN:VCARD\nFN:Bia\nTEL;waid=5511988887777:+55 11 98888-7777\nEND:VCARD",
            ),
        ];
        let mut m = wa::Message::default();
        m.contacts_array_message = MessageField::some(lista);
        let i = descrever(&bruto(&m)).expect("vários contatos");
        assert_eq!(i.contatos.len(), 2, "vários contatos: {i:?}");
        assert_eq!(i.contatos[0].numero, "");
        assert_eq!(i.contatos[0].telefone, "+55 62 3333-4444");
        assert_eq!(i.contatos[1].numero, "5511988887777");
    }

    #[test]
    fn vcard_com_waid_invalido_fica_sem_whatsapp() {
        for waid in ["abc", "123", "5562@s.whatsapp.net", "1234567890123456"] {
            let c = ler_vcard(
                "X",
                &format!("BEGIN:VCARD\nFN:X\nTEL;waid={waid}:+55 62\nEND:VCARD"),
            );
            assert_eq!(
                c.numero, "",
                "waid {waid:?} não deveria virar número de WhatsApp"
            );
        }
    }

    #[test]
    fn mencoes_e_todos_vem_do_contexto() {
        let mut ci = wa::ContextInfo::default();
        ci.mentioned_jid = vec!["1@lid".to_owned()];
        ci.non_jid_mentions = Some(1);
        let mut x = ImageMessage::default();
        x.context_info = MessageField::some(ci);
        let b = bruto(&com_imagem(x));
        assert_eq!(mencoes(&b), ["1@lid"]);
        assert!(menciona_todos(&b));
        assert!(mencoes(&[]).is_empty());
        assert!(!menciona_todos(&[]));
    }

    #[test]
    fn album_vem_da_associacao_e_so_da_de_album() {
        use wa::message_association::AssociationType;
        let associada = |tipo| {
            let mut pai = wa::MessageKey::default();
            pai.id = Some("ALB1".to_owned());
            let mut associacao = wa::MessageAssociation::default();
            associacao.association_type = Some(tipo);
            associacao.parent_message_key = MessageField::some(pai);
            let mut contexto = wa::MessageContextInfo::default();
            contexto.message_association = MessageField::some(associacao);
            let mut m = com_imagem(ImageMessage::default());
            m.message_context_info = MessageField::some(contexto);
            m
        };
        assert_eq!(
            album_da_mensagem(&associada(AssociationType::MEDIA_ALBUM)),
            "ALB1"
        );
        assert_eq!(
            album_da_mensagem(&associada(AssociationType::MEDIA_POLL)),
            ""
        );
        assert_eq!(album_da_mensagem(&com_imagem(ImageMessage::default())), "");
    }

    #[test]
    fn opcoes_de_enquete_validadas() {
        let o = |l: &[&str]| l.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        assert_eq!(
            validar_opcoes(&o(&[" Sim ", "Não"])),
            Ok(o(&["Sim", "Não"]))
        );
        assert_eq!(
            validar_opcoes(&o(&["a", "a"])),
            Err(ErroEnquete::OpcaoVaziaOuRepetida)
        );
        assert_eq!(
            validar_opcoes(&o(&["a", " "])),
            Err(ErroEnquete::OpcaoVaziaOuRepetida)
        );
        assert_eq!(validar_opcoes(&o(&["a"])), Err(ErroEnquete::Quantidade));
        assert_eq!(
            ErroEnquete::Quantidade.to_string(),
            "a enquete precisa de 2 a 12 opções"
        );
    }

    #[test]
    fn opcao_vazia_ou_repetida_vem_antes_da_quantidade() {
        let o = |l: &[&str]| l.iter().map(|s| (*s).to_owned()).collect::<Vec<_>>();
        assert_eq!(
            validar_opcoes(&o(&[" "])),
            Err(ErroEnquete::OpcaoVaziaOuRepetida)
        );
        let mut muitas: Vec<String> = (0..13).map(|i| i.to_string()).collect();
        muitas.push("0".to_owned());
        assert_eq!(
            validar_opcoes(&muitas),
            Err(ErroEnquete::OpcaoVaziaOuRepetida)
        );
        muitas.pop();
        assert_eq!(validar_opcoes(&muitas), Err(ErroEnquete::Quantidade));
    }
}
