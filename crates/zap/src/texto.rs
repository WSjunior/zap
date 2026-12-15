//! Textos da CLI: a mensagem lida da entrada padrão, o texto entre aspas com escapes e o JSON com
//! o escape de HTML.

use std::io::{self, Read};

use thiserror::Error;
use unicode_properties::{GeneralCategoryGroup, UnicodeGeneralCategory as _};

/// A entrada padrão não trouxe a mensagem.
#[derive(Debug, Error)]
pub(crate) enum ErroTexto {
    /// Só espaços e quebras de linha.
    #[error(
        "mensagem vazia: envie o texto pela entrada padrão (ex.: echo oi | zap send --to Teste)"
    )]
    Vazia,
    /// A leitura falhou.
    #[error(transparent)]
    Io(#[from] io::Error),
}

/// Lê a mensagem da entrada padrão e tira só os espaços e as quebras de linha do fim.
///
/// # Errors
///
/// [`ErroTexto::Vazia`] sem texto e [`ErroTexto::Io`] quando a leitura falha.
pub(crate) fn ler_texto(entrada: &mut dyn Read) -> Result<String, ErroTexto> {
    let mut texto = String::new();
    entrada.read_to_string(&mut texto)?;
    let texto = texto.trim_end_matches([' ', '\t', '\r', '\n']);
    if texto.trim().is_empty() {
        Err(ErroTexto::Vazia)
    } else {
        Ok(texto.to_owned())
    }
}

/// O texto entre aspas: aspas e barra invertida escapadas, os escapes curtos de controle e `\x`,
/// `\u` ou `\U` para o que a tabela Unicode não dá como imprimível (só o espaço ASCII conta entre
/// os separadores).
pub(crate) fn citar(texto: &str) -> String {
    let mut saida = String::with_capacity(texto.len() + 2);
    saida.push('"');
    for c in texto.chars() {
        match c {
            '"' => saida.push_str("\\\""),
            '\\' => saida.push_str("\\\\"),
            '\u{7}' => saida.push_str("\\a"),
            '\u{8}' => saida.push_str("\\b"),
            '\u{c}' => saida.push_str("\\f"),
            '\n' => saida.push_str("\\n"),
            '\r' => saida.push_str("\\r"),
            '\t' => saida.push_str("\\t"),
            '\u{b}' => saida.push_str("\\v"),
            c if imprimivel(c) => saida.push(c),
            c if u32::from(c) < 0x80 => saida.push_str(&format!("\\x{:02x}", u32::from(c))),
            c if u32::from(c) < 0x1_0000 => saida.push_str(&format!("\\u{:04x}", u32::from(c))),
            c => saida.push_str(&format!("\\U{:08x}", u32::from(c))),
        }
    }
    saida.push('"');
    saida
}

/// O JSON com o escape de HTML: `<`, `>`, `&`, U+2028 e U+2029 viram `<`, `>`, `&`, ` ` e ` `.
/// Esses caracteres só aparecem dentro de strings num JSON válido, então a troca no texto inteiro
/// basta.
pub(crate) fn escapar_html(json: &str) -> String {
    json.replace('<', "\\u003c")
        .replace('>', "\\u003e")
        .replace('&', "\\u0026")
        .replace('\u{2028}', "\\u2028")
        .replace('\u{2029}', "\\u2029")
}

/// Se o caractere é imprimível: letras, marcas, números, pontuação, símbolos e o espaço ASCII.
fn imprimivel(c: char) -> bool {
    c == ' '
        || matches!(
            c.general_category_group(),
            GeneralCategoryGroup::Letter
                | GeneralCategoryGroup::Mark
                | GeneralCategoryGroup::Number
                | GeneralCategoryGroup::Punctuation
                | GeneralCategoryGroup::Symbol
        )
}

#[cfg(test)]
mod tests {
    use super::{ErroTexto, citar, escapar_html, ler_texto};

    #[test]
    fn ler_texto_preserva_conteudo_e_remove_quebra_final() {
        let mut entrada = "Olá, \"mundo\"\n\nsegunda linha com ação\n\n".as_bytes();
        assert_eq!(
            ler_texto(&mut entrada).expect("texto"),
            "Olá, \"mundo\"\n\nsegunda linha com ação"
        );
    }

    #[test]
    fn ler_texto_vazio_falha() {
        let mut entrada = " \n\n".as_bytes();
        let erro = ler_texto(&mut entrada).expect_err("texto vazio");
        assert!(matches!(erro, ErroTexto::Vazia));
        assert_eq!(
            erro.to_string(),
            "mensagem vazia: envie o texto pela entrada padrão (ex.: echo oi | zap send --to Teste)"
        );
    }

    #[test]
    fn citar_segue_o_strconv_quote_do_go() {
        // Texto comum, acento e emoji, aspas e barra, controles curtos, `\x` e `\u`.
        assert_eq!(citar("Teste"), "\"Teste\"");
        assert_eq!(citar("Família 🎉"), "\"Família 🎉\"");
        assert_eq!(citar("a\"b\\c"), "\"a\\\"b\\\\c\"");
        assert_eq!(citar("l1\nl2\tt\r"), "\"l1\\nl2\\tt\\r\"");
        assert_eq!(citar("\u{7}\u{1b}\u{7f}"), "\"\\a\\x1b\\x7f\"");
        assert_eq!(citar("a\u{a0}b\u{200b}c"), "\"a\\u00a0b\\u200bc\"");
        assert_eq!(citar(""), "\"\"");
    }

    #[test]
    fn json_escapa_html_como_o_go() {
        assert_eq!(
            escapar_html("{\"ultimo_erro\":\"a<b>&c\u{2028}\"}"),
            "{\"ultimo_erro\":\"a\\u003cb\\u003e\\u0026c\\u2028\"}"
        );
    }
}
