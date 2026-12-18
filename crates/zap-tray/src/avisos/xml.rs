//! O conteúdo dos toasts do Windows, puro e testado também no Linux: o XML de cada [`Aviso`],
//! a tag que liga o toast à conversa (para substituir e remover) e a chave do clique.
//!
//! O esquema do XML é o de "App notification content schema" da Microsoft
//! (<https://learn.microsoft.com/windows/apps/develop/notifications/app-notifications/app-notifications-schema>).

use std::collections::hash_map::DefaultHasher;
use std::hash::{Hash, Hasher};

use super::{ACAO_ABRIR, ACAO_ATENDER, ACAO_LIDA, ACAO_RECUSAR, Aviso};

/// O grupo de todos os toasts do zap: a tag diz a conversa, o grupo diz que é do zap.
#[cfg(windows)]
pub(crate) const GRUPO: &str = "zap";
/// O tamanho máximo da tag de um toast desde o Creators Update do Windows 10.
const TAG_MAXIMA: usize = 64;

/// O XML do toast do `aviso`. O clique no corpo é o [`ACAO_ABRIR`]; os botões são "Abrir" e
/// "Marcar como lida" (fora do modo anônimo), ou "Recusar" e "Atender" na chamada, que fica na
/// tela até alguém responder (o cenário `incomingCall`).
pub(crate) fn toast(aviso: &Aviso) -> String {
    if aviso.chamada.is_some() {
        return montar(
            r#" scenario="incomingCall""#,
            &aviso.titulo,
            &aviso.corpo,
            &[("Recusar", ACAO_RECUSAR), ("Atender", ACAO_ATENDER)],
        );
    }
    let mut botoes = vec![("Abrir", ACAO_ABRIR)];
    if aviso.com_lida {
        botoes.push(("Marcar como lida", ACAO_LIDA));
    }
    montar("", &aviso.titulo, &aviso.corpo, &botoes)
}

/// O XML de um toast avulso (os do `zap atualizar --avisar`): título, corpo e os `botoes`, cada
/// um com o rótulo e a chave que volta no clique.
#[cfg(windows)]
pub(crate) fn avulso(titulo: &str, corpo: &str, botoes: &[(&str, &str)]) -> String {
    montar("", titulo, corpo, botoes)
}

/// O XML do toast: o clique no corpo traz o [`ACAO_ABRIR`]; `cenario` é o atributo do cenário,
/// vazio no toast comum.
fn montar(cenario: &str, titulo: &str, corpo: &str, botoes: &[(&str, &str)]) -> String {
    let acoes = if botoes.is_empty() {
        String::new()
    } else {
        let botoes: String = botoes
            .iter()
            .map(|(rotulo, chave)| {
                format!(
                    r#"<action content="{}" arguments="{}"/>"#,
                    escapar(rotulo),
                    escapar(chave)
                )
            })
            .collect();
        format!("<actions>{botoes}</actions>")
    };
    format!(
        concat!(
            r#"<toast launch="{abrir}"{cenario}>"#,
            r#"<visual><binding template="ToastGeneric">"#,
            "<text>{titulo}</text><text>{corpo}</text>",
            "</binding></visual>",
            "{acoes}",
            "</toast>"
        ),
        abrir = ACAO_ABRIR,
        cenario = cenario,
        titulo = escapar(titulo),
        corpo = escapar(corpo),
        acoes = acoes,
    )
}

/// A tag do toast do `alvo` (o JID da conversa ou o alvo da chamada). Um toast novo com a mesma
/// tag e o mesmo [`GRUPO`] substitui o anterior. O alvo que passa do limite do Windows vira um
/// resumo de tamanho fixo.
pub(crate) fn tag(alvo: &str) -> String {
    if alvo.len() <= TAG_MAXIMA {
        return alvo.to_owned();
    }
    let mut resumo = DefaultHasher::new();
    alvo.hash(&mut resumo);
    format!("{:016x}", resumo.finish())
}

/// A chave da ação nos argumentos da ativação: o clique no corpo traz o `launch`, e um
/// argumento vazio também vale como [`ACAO_ABRIR`].
pub(crate) fn chave(argumentos: &str) -> &str {
    if argumentos.is_empty() {
        ACAO_ABRIR
    } else {
        argumentos
    }
}

/// Escapa o texto para dentro de um elemento XML. Os caracteres de controle que o XML 1.0 não
/// aceita (comuns em texto copiado de PDF) viram espaço: com eles o toast não carrega.
fn escapar(texto: &str) -> String {
    let mut escapado = String::with_capacity(texto.len());
    for c in texto.chars() {
        match c {
            '&' => escapado.push_str("&amp;"),
            '<' => escapado.push_str("&lt;"),
            '>' => escapado.push_str("&gt;"),
            '"' => escapado.push_str("&quot;"),
            '\'' => escapado.push_str("&apos;"),
            '\t' | '\n' | '\r' => escapado.push(c),
            '\u{0}'..='\u{1f}' => escapado.push(' '),
            _ => escapado.push(c),
        }
    }
    escapado
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::avisos::CORPO_CHAMADA;

    fn aviso(com_lida: bool) -> Aviso {
        Aviso {
            conversa: "g@g.us".to_owned(),
            titulo: "Futebol".to_owned(),
            corpo: "Marcos: <b>gol</b> & \"festa\"".to_owned(),
            com_lida,
            chamada: None,
        }
    }

    #[test]
    fn toast_da_conversa_com_abrir_e_marcar_como_lida() {
        assert_eq!(
            toast(&aviso(true)),
            concat!(
                r#"<toast launch="default">"#,
                r#"<visual><binding template="ToastGeneric">"#,
                "<text>Futebol</text>",
                "<text>Marcos: &lt;b&gt;gol&lt;/b&gt; &amp; &quot;festa&quot;</text>",
                "</binding></visual>",
                r#"<actions><action content="Abrir" arguments="default"/>"#,
                r#"<action content="Marcar como lida" arguments="lida"/></actions>"#,
                "</toast>"
            )
        );
    }

    #[test]
    fn caracteres_de_controle_viram_espaco_e_o_resto_fica() {
        assert_eq!(
            escapar("a\u{b}b\u{c}c\u{0}d\te\nf<&"),
            "a b c d\te\nf&lt;&amp;"
        );
    }

    #[test]
    fn toast_no_modo_anonimo_so_abre() {
        let xml = toast(&aviso(false));
        assert!(
            xml.contains(r#"<actions><action content="Abrir" arguments="default"/></actions>"#)
        );
        assert!(!xml.contains("lida"));
    }

    #[test]
    fn toast_da_chamada_fica_na_tela_com_recusar_e_atender() {
        let xml = toast(&Aviso {
            conversa: "a@s.whatsapp.net".to_owned(),
            titulo: "Ana".to_owned(),
            corpo: CORPO_CHAMADA.to_owned(),
            com_lida: false,
            chamada: Some("C1".to_owned()),
        });
        assert!(xml.starts_with(r#"<toast launch="default" scenario="incomingCall">"#));
        assert!(xml.contains(concat!(
            r#"<actions><action content="Recusar" arguments="recusar"/>"#,
            r#"<action content="Atender" arguments="atender"/></actions>"#
        )));
        assert!(xml.contains("<text>Chamada de voz · conta pessoal</text>"));
    }

    #[test]
    fn toast_sem_botoes_nao_tem_acoes() {
        let xml = montar("", "zap", "Versão 0.3.0 instalada", &[]);
        assert_eq!(
            xml,
            concat!(
                r#"<toast launch="default"><visual><binding template="ToastGeneric">"#,
                "<text>zap</text><text>Versão 0.3.0 instalada</text>",
                "</binding></visual></toast>"
            )
        );
    }

    #[test]
    fn tag_e_o_alvo_ate_o_limite_do_windows() {
        assert_eq!(
            tag("5511900000001@s.whatsapp.net"),
            "5511900000001@s.whatsapp.net"
        );
        assert_eq!(tag("chamada/C1"), "chamada/C1");
        let longo = "x".repeat(TAG_MAXIMA + 1);
        assert_eq!(tag(&longo).len(), 16);
        assert_eq!(tag(&longo), tag(&longo), "o mesmo alvo dá a mesma tag");
    }

    #[test]
    fn clique_sem_argumento_abre() {
        assert_eq!(chave(""), "default");
        assert_eq!(chave("lida"), "lida");
    }
}
