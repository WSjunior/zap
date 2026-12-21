//! Regras da lista de conversas: prévia da última mensagem, filtros e busca.

use crate::api::{Conversa, ConversaExt};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub(crate) enum Filtro {
    #[default]
    Tudo,
    NaoLidas,
    Favoritas,
    Grupos,
}

impl Filtro {
    pub(crate) const TODOS: [Filtro; 4] = [
        Filtro::Tudo,
        Filtro::NaoLidas,
        Filtro::Favoritas,
        Filtro::Grupos,
    ];

    pub(crate) fn rotulo(self) -> &'static str {
        match self {
            Filtro::Tudo => "Tudo",
            Filtro::NaoLidas => "Não lidas",
            Filtro::Favoritas => "Favoritas",
            Filtro::Grupos => "Grupos",
        }
    }

    pub(crate) fn aceita(self, c: &Conversa) -> bool {
        match self {
            Filtro::Tudo => true,
            Filtro::NaoLidas => c.nao_lida(),
            Filtro::Favoritas => c.favorita,
            Filtro::Grupos => c.eh_grupo(),
        }
    }
}

/// Tipo de mídia mostrado com ícone antes do texto da prévia.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum TipoPrevia {
    Foto,
    Video,
    Audio,
    Documento,
    Figurinha,
    Contato,
    Enquete,
    /// Linha de ligação: sem recibo, então sem tique.
    Chamada,
    Apagada,
}

/// Rótulo da mídia como o WhatsApp mostra na lista e nas citações (`ROTULOS` da página).
pub(crate) fn rotulo_tipo(tipo: &str) -> Option<(TipoPrevia, &'static str)> {
    Some(match tipo {
        "imagem" => (TipoPrevia::Foto, "Foto"),
        "video" => (TipoPrevia::Video, "Vídeo"),
        "audio" => (TipoPrevia::Audio, "Áudio"),
        "documento" => (TipoPrevia::Documento, "Documento"),
        "figurinha" => (TipoPrevia::Figurinha, "Figurinha"),
        "contato" => (TipoPrevia::Contato, "Contato"),
        "enquete" => (TipoPrevia::Enquete, "Enquete"),
        "chamada" => (TipoPrevia::Chamada, "Ligação de voz"),
        _ => return None,
    })
}

/// Prévia da última mensagem: autor (em grupo), ícone do tipo e texto.
#[derive(Debug, Clone, PartialEq)]
pub(crate) struct Previa {
    pub autor: Option<String>,
    pub tipo: Option<TipoPrevia>,
    pub texto: String,
}

pub(crate) fn previa(c: &Conversa) -> Previa {
    let autor = (c.eh_grupo() && !c.ultima_de_mim && !c.ultima_autor.is_empty())
        .then(|| primeiro_nome(&c.ultima_autor).to_owned());
    if c.ultima_apagada {
        let texto = if c.ultima_de_mim {
            "Você apagou esta mensagem"
        } else {
            "Esta mensagem foi apagada"
        };
        return Previa {
            autor,
            tipo: Some(TipoPrevia::Apagada),
            texto: texto.into(),
        };
    }
    let mut texto = c.ultima_texto.replace('\n', " ");
    // O histórico grava "Chamada de voz perdida"; a lista do WhatsApp diz "Ligação".
    if c.ultima_tipo == "chamada"
        && let Some(resto) = texto.strip_prefix("Chamada")
    {
        texto = format!("Ligação{resto}");
    }
    match rotulo_tipo(&c.ultima_tipo) {
        Some((tipo, rotulo)) => Previa {
            autor,
            tipo: Some(tipo),
            texto: if texto.is_empty() {
                rotulo.into()
            } else {
                texto
            },
        },
        None => Previa {
            autor,
            tipo: None,
            texto,
        },
    }
}

/// Primeiro nome para a prévia em grupo ("Bruno Lima" vira "Junior"); números ficam inteiros.
pub(crate) fn primeiro_nome(nome: &str) -> &str {
    if nome.starts_with('+') || nome.chars().next().is_some_and(|c| c.is_ascii_digit()) {
        return nome;
    }
    nome.split_whitespace().next().unwrap_or(nome)
}

/// Normaliza para busca: minúsculas, sem acentos.
pub(crate) fn normalizar(s: &str) -> String {
    s.chars()
        .flat_map(char::to_lowercase)
        .map(|c| match c {
            'á' | 'à' | 'â' | 'ã' | 'ä' => 'a',
            'é' | 'è' | 'ê' | 'ë' => 'e',
            'í' | 'ì' | 'î' | 'ï' => 'i',
            'ó' | 'ò' | 'ô' | 'õ' | 'ö' => 'o',
            'ú' | 'ù' | 'û' | 'ü' => 'u',
            'ç' => 'c',
            'ñ' => 'n',
            c => c,
        })
        .collect()
}

/// A conversa casa com a busca pelo nome ou pelo número.
pub(crate) fn casa_busca(c: &Conversa, termo: &str) -> bool {
    let t = normalizar(termo.trim());
    if t.is_empty() {
        return true;
    }
    let digitos: String = t.chars().filter(char::is_ascii_digit).collect();
    normalizar(&c.nome).contains(&t)
        || (!digitos.is_empty() && digitos.len() >= 3 && c.numero.contains(&digitos))
}

/// Iniciais do avatar sem foto (até duas letras).
pub(crate) fn iniciais(nome: &str) -> String {
    let partes: Vec<&str> = nome
        .split_whitespace()
        .filter(|p| p.chars().next().is_some_and(char::is_alphanumeric))
        .collect();
    match partes.as_slice() {
        [] => String::new(),
        [um] => um.chars().take(2).flat_map(char::to_uppercase).collect(),
        [primeiro, .., ultimo] => primeiro
            .chars()
            .take(1)
            .chain(ultimo.chars().take(1))
            .flat_map(char::to_uppercase)
            .collect(),
    }
}

/// Número com DDI e DDD digitado numa busca (`+55 (11) 90000-3101` vira `5511900003101`): sem
/// `+ ( ) . -` e espaços, de 10 a 15 dígitos, sem zero à esquerda.
pub(crate) fn numero_digitado(termo: &str) -> Option<String> {
    let limpo: String = termo
        .trim()
        .chars()
        .filter(|c| !matches!(c, '+' | '(' | ')' | '.' | '-' | ' '))
        .collect();
    let valido = (10..=15).contains(&limpo.len())
        && limpo.chars().all(|c| c.is_ascii_digit())
        && !limpo.starts_with('0');
    valido.then_some(limpo)
}

/// O número digitado como contato do WhatsApp (`<número>@s.whatsapp.net`), para a busca
/// oferecê-lo como primeira opção.
pub(crate) fn contato_digitado(termo: &str) -> Option<zap_api::Contato> {
    numero_digitado(termo).map(|n| zap_api::Contato {
        jid: format!("{n}@s.whatsapp.net"),
        nome: n.clone(),
        numero: n,
        ..Default::default()
    })
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn numero_digitado_com_ddi_e_ddd() {
        assert_eq!(
            numero_digitado("+55 (11) 90000-3101").as_deref(),
            Some("5511900003101")
        );
        assert_eq!(
            numero_digitado("55.11.9000.3101").as_deref(),
            Some("551190003101")
        );
        assert_eq!(numero_digitado("123456789"), None);
        assert_eq!(numero_digitado("0551190003101"), None);
        assert_eq!(numero_digitado("1234567890123456"), None);
        assert_eq!(numero_digitado("55 11 abc"), None);
    }

    fn conversa() -> Conversa {
        Conversa {
            jid: "1@g.us".into(),
            nome: "Teste".into(),
            tipo: "grupo".into(),
            ultima_autor: "Bruno Lima".into(),
            ultima_texto: "oi\ntudo".into(),
            ultima_tipo: "texto".into(),
            ..Default::default()
        }
    }

    #[test]
    fn previa_em_grupo_tem_primeiro_nome_do_autor() {
        let p = previa(&conversa());
        assert_eq!(p.autor.as_deref(), Some("Bruno"));
        assert_eq!(p.texto, "oi tudo");
    }

    #[test]
    fn previa_de_midia_sem_legenda_usa_o_rotulo() {
        let mut c = conversa();
        c.ultima_tipo = "imagem".into();
        c.ultima_texto.clear();
        let p = previa(&c);
        assert_eq!(p.tipo, Some(TipoPrevia::Foto));
        assert_eq!(p.texto, "Foto");
    }

    #[test]
    fn tela_chamada_previa_da_lista_com_o_icone_da_ligacao() {
        let mut c = conversa();
        c.jid = "5511900000011@s.whatsapp.net".into();
        c.ultima_tipo = "chamada".into();
        c.ultima_texto = "Chamada de voz perdida".into();
        let p = previa(&c);
        assert_eq!(p.tipo, Some(TipoPrevia::Chamada));
        assert_eq!(p.texto, "Ligação de voz perdida");
        c.ultima_texto = "Chamada de vídeo".into();
        assert_eq!(previa(&c).texto, "Ligação de vídeo");
    }

    #[test]
    fn previa_de_apagada_propria() {
        let mut c = conversa();
        c.ultima_apagada = true;
        c.ultima_de_mim = true;
        assert_eq!(previa(&c).texto, "Você apagou esta mensagem");
        assert_eq!(previa(&c).autor, None);
    }

    #[test]
    fn filtros() {
        let mut c = conversa();
        assert!(Filtro::Grupos.aceita(&c));
        assert!(!Filtro::NaoLidas.aceita(&c));
        c.marcada_nao_lida = true;
        assert!(Filtro::NaoLidas.aceita(&c));
        assert!(!Filtro::Favoritas.aceita(&c));
    }

    #[test]
    fn busca_sem_acento_e_por_numero() {
        let mut c = conversa();
        c.nome = "João Café".into();
        c.numero = "5511900000001".into();
        assert!(casa_busca(&c, "joao"));
        assert!(casa_busca(&c, "CAFE"));
        assert!(casa_busca(&c, "1190"));
        assert!(!casa_busca(&c, "maria"));
    }

    #[test]
    fn iniciais_do_avatar() {
        assert_eq!(iniciais("Bruno Lima"), "BL");
        assert_eq!(iniciais("Ana"), "AN");
        assert_eq!(iniciais(""), "");
    }
}
