//! Formatação do texto das mensagens como o WhatsApp: `*negrito*`, `_itálico_`, `~tachado~`,
//! ```` ```mono``` ````, `` `código` ``, links clicáveis e menções `@número` trocadas pelo nome.
//! O marcador de abertura não pode vir colado a letra ou número, e o conteúdo não começa nem
//! termina com espaço.

use std::collections::BTreeMap;
use std::ops::Range;

#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct Estilo {
    pub negrito: bool,
    pub italico: bool,
    pub tachado: bool,
    pub mono: bool,
}

/// Texto pronto para exibir: sem os marcadores, com as faixas de estilo, links e menções.
#[derive(Debug, Clone, Default, PartialEq)]
pub(crate) struct Rico {
    pub texto: String,
    pub estilos: Vec<(Range<usize>, Estilo)>,
    pub links: Vec<(Range<usize>, String)>,
    pub mencoes: Vec<Range<usize>>,
}

impl Rico {
    fn empurrar(&mut self, trecho: &str, estilo: Estilo) {
        let inicio = self.texto.len();
        self.texto.push_str(trecho);
        if estilo != Estilo::default() && !trecho.is_empty() {
            self.estilos.push((inicio..self.texto.len(), estilo));
        }
    }
}

/// Formata `texto`. `mencoes` traduz o número (sem `@`) para o nome; `todos` diz se a mensagem
/// marca todo o grupo (só então `@todos` vira menção).
pub(crate) fn formatar(texto: &str, mencoes: &BTreeMap<String, String>, todos: bool) -> Rico {
    let mut r = Rico::default();
    let mut ultimo = 0;
    for (faixa, url) in achar_links(texto) {
        formatar_trecho(
            &mut r,
            &texto[ultimo..faixa.start],
            Estilo::default(),
            mencoes,
            todos,
        );
        let inicio = r.texto.len();
        r.texto.push_str(&texto[faixa.clone()]);
        r.links.push((inicio..r.texto.len(), url));
        ultimo = faixa.end;
    }
    formatar_trecho(&mut r, &texto[ultimo..], Estilo::default(), mencoes, todos);
    r
}

fn alnum_antes(s: &str, i: usize) -> bool {
    s[..i]
        .chars()
        .next_back()
        .is_some_and(char::is_alphanumeric)
}

fn alnum_depois(s: &str, i: usize) -> bool {
    s[i..].chars().next().is_some_and(char::is_alphanumeric)
}

/// Procura o fechamento do marcador `m` aberto em `abre` (índice logo após o marcador).
fn fechamento(s: &str, abre: usize, m: &str) -> Option<usize> {
    let multilinha = m == "```";
    let mut busca = abre;
    while let Some(rel) = s[busca..].find(m) {
        let fecha = busca + rel;
        let conteudo = &s[abre..fecha];
        if !multilinha && conteudo.contains('\n') {
            return None;
        }
        let ok = !conteudo.is_empty()
            && (multilinha
                || (!conteudo.starts_with(char::is_whitespace)
                    && !conteudo.ends_with(char::is_whitespace)))
            && !alnum_depois(s, fecha + m.len());
        if ok {
            return Some(fecha);
        }
        busca = fecha + m.len();
    }
    None
}

fn formatar_trecho(
    r: &mut Rico,
    s: &str,
    estilo: Estilo,
    mencoes: &BTreeMap<String, String>,
    todos: bool,
) {
    let mut ultimo = 0;
    let mut i = 0;
    while i < s.len() {
        let resto = &s[i..];
        let marcador = if resto.starts_with("```") {
            Some("```")
        } else {
            match resto.as_bytes()[0] {
                b'*' => Some("*"),
                b'_' => Some("_"),
                b'~' => Some("~"),
                b'`' => Some("`"),
                _ => None,
            }
        };
        if let Some(m) = marcador
            && !alnum_antes(s, i)
            && let Some(fecha) = fechamento(s, i + m.len(), m)
        {
            com_mencoes(r, &s[ultimo..i], estilo, mencoes, todos);
            let mut novo = estilo;
            match m {
                "*" => novo.negrito = true,
                "_" => novo.italico = true,
                "~" => novo.tachado = true,
                _ => novo.mono = true,
            }
            let dentro = &s[i + m.len()..fecha];
            if novo.mono {
                r.empurrar(dentro, novo);
            } else {
                formatar_trecho(r, dentro, novo, mencoes, todos);
            }
            i = fecha + m.len();
            ultimo = i;
            continue;
        }
        i += resto.chars().next().map_or(1, char::len_utf8);
    }
    com_mencoes(r, &s[ultimo..], estilo, mencoes, todos);
}

fn com_mencoes(
    r: &mut Rico,
    s: &str,
    estilo: Estilo,
    mencoes: &BTreeMap<String, String>,
    todos: bool,
) {
    let mut ultimo = 0;
    let mut i = 0;
    while let Some(rel) = s[i..].find('@') {
        let at = i + rel;
        let fim = s[at + 1..]
            .find(|c: char| !c.is_alphanumeric())
            .map_or(s.len(), |n| at + 1 + n);
        let palavra = &s[at + 1..fim];
        let nome = if palavra.chars().all(|c| c.is_ascii_digit()) && palavra.len() >= 5 {
            mencoes.get(palavra).cloned()
        } else if todos
            && matches!(
                palavra.to_lowercase().as_str(),
                "todos" | "all" | "everyone"
            )
        {
            Some(palavra.to_owned())
        } else {
            None
        };
        if let Some(nome) = nome {
            r.empurrar(&s[ultimo..at], estilo);
            let inicio = r.texto.len();
            r.empurrar(&format!("@{nome}"), estilo);
            r.mencoes.push(inicio..r.texto.len());
            ultimo = fim;
        }
        i = fim.max(at + 1);
    }
    r.empurrar(&s[ultimo..], estilo);
}

/// Links `http(s)://` e `www.`, sem a pontuação final (como o `RE_LINK` da página).
pub(crate) fn achar_links(texto: &str) -> Vec<(Range<usize>, String)> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < texto.len() {
        let resto = &texto[i..];
        let comeca = ["https://", "http://", "www."].iter().any(|p| {
            resto
                .get(..p.len())
                .is_some_and(|r| r.eq_ignore_ascii_case(p))
        });
        if comeca && !alnum_antes(texto, i) {
            let mut fim = resto
                .find(|c: char| c.is_whitespace() || matches!(c, '<' | '>' | '"'))
                .map_or(texto.len(), |n| i + n);
            while fim > i
                && texto[..fim]
                    .chars()
                    .next_back()
                    .is_some_and(|c| ".,;:!?)]'".contains(c))
            {
                fim -= 1;
            }
            let trecho = &texto[i..fim];
            if trecho.len() > 4 {
                let url = if trecho.to_lowercase().starts_with("www.") {
                    format!("https://{trecho}")
                } else {
                    trecho.to_owned()
                };
                out.push((i..fim, url));
                i = fim;
                continue;
            }
        }
        i += resto.chars().next().map_or(1, char::len_utf8);
    }
    out
}

/// Realces do compositor: a formatação ao vivo mantém os marcadores e estiliza o conteúdo.
pub(crate) fn realces_ao_vivo(texto: &str) -> Vec<(Range<usize>, Estilo)> {
    let mut out = Vec::new();
    let mut i = 0;
    while i < texto.len() {
        let resto = &texto[i..];
        let m = if resto.starts_with("```") {
            Some("```")
        } else {
            match resto.as_bytes()[0] {
                b'*' => Some("*"),
                b'_' => Some("_"),
                b'~' => Some("~"),
                _ => None,
            }
        };
        if let Some(m) = m
            && !alnum_antes(texto, i)
            && let Some(fecha) = fechamento(texto, i + m.len(), m)
        {
            let mut e = Estilo::default();
            match m {
                "*" => e.negrito = true,
                "_" => e.italico = true,
                "~" => e.tachado = true,
                _ => e.mono = true,
            }
            out.push((i..fecha + m.len(), e));
            i += m.len();
            continue;
        }
        i += resto.chars().next().map_or(1, char::len_utf8);
    }
    out
}

#[cfg(test)]
mod testes {
    use super::*;

    fn f(t: &str) -> Rico {
        formatar(t, &BTreeMap::new(), false)
    }

    #[test]
    fn negrito_italico_tachado_e_mono() {
        let r = f("*negrito* _itálico_ ~tachado~ ```mono```");
        assert_eq!(r.texto, "negrito itálico tachado mono");
        let estilos: Vec<_> = r
            .estilos
            .iter()
            .map(|(f, e)| (&r.texto[f.clone()], *e))
            .collect();
        assert_eq!(estilos[0].0, "negrito");
        assert!(estilos[0].1.negrito);
        assert!(estilos[1].1.italico);
        assert!(estilos[2].1.tachado);
        assert!(estilos[3].1.mono);
    }

    #[test]
    fn marcador_colado_em_palavra_nao_formata() {
        assert_eq!(f("2*3*4").texto, "2*3*4");
        assert_eq!(f("nome_do_arquivo").texto, "nome_do_arquivo");
        assert_eq!(f("* solto *").texto, "* solto *");
    }

    #[test]
    fn formatacao_aninhada() {
        let r = f("*negrito _e itálico_*");
        assert_eq!(r.texto, "negrito e itálico");
        assert!(r.estilos.iter().any(|(_, e)| e.negrito && e.italico));
    }

    #[test]
    fn link_sem_pontuacao_final() {
        let r = f("veja https://www.whatsapp.com.");
        assert_eq!(r.links.len(), 1);
        assert_eq!(&r.texto[r.links[0].0.clone()], "https://www.whatsapp.com");
        let r = f("www.exemplo.com.br/a");
        assert_eq!(r.links[0].1, "https://www.exemplo.com.br/a");
    }

    #[test]
    fn mencao_vira_nome_conhecido() {
        let mut m = BTreeMap::new();
        m.insert("5564999990000".to_owned(), "Junior".to_owned());
        let r = formatar("oi @5564999990000 e @123", &m, false);
        assert_eq!(r.texto, "oi @Junior e @123");
        assert_eq!(&r.texto[r.mencoes[0].clone()], "@Junior");
        assert_eq!(r.mencoes.len(), 1);
    }

    #[test]
    fn todos_so_com_marcacao() {
        assert!(
            formatar("@todos", &BTreeMap::new(), false)
                .mencoes
                .is_empty()
        );
        assert_eq!(formatar("@todos", &BTreeMap::new(), true).mencoes.len(), 1);
    }

    #[test]
    fn ao_vivo_mantem_os_marcadores() {
        let r = realces_ao_vivo("um *dois* tres");
        assert_eq!(r.len(), 1);
        assert_eq!(r[0].0, 3..9);
    }
}
