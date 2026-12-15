//! A saída do `zap sql`: a tabela alinhada (com dois espaços entre as colunas) e o TSV, com cada
//! registro numa linha só.

use std::io::{self, Write};

use zap_historico::Resultado;

/// Espaços entre uma coluna e a seguinte.
const ESPACAMENTO: usize = 2;

/// A tabela alinhada, com o aviso de corte na mesma saída.
///
/// # Errors
///
/// A falha de escrita.
pub(crate) fn formatar_tabela(saida: &mut dyn Write, resultado: &Resultado) -> io::Result<()> {
    let linhas: Vec<Vec<String>> = std::iter::once(resultado.colunas.clone())
        .chain(
            resultado
                .linhas
                .iter()
                .map(|linha| linha.iter().map(|v| escapar(v)).collect()),
        )
        .collect();
    // A última célula de cada linha não é coluna alinhada: sai sem preenchimento.
    let colunas = resultado.colunas.len().saturating_sub(1);
    let larguras: Vec<usize> = (0..colunas)
        .map(|i| {
            linhas
                .iter()
                .map(|linha| linha.get(i).map_or(0, |v| v.chars().count()))
                .max()
                .unwrap_or(0)
                + ESPACAMENTO
        })
        .collect();
    for linha in &linhas {
        let mut texto = String::new();
        for (i, valor) in linha.iter().enumerate() {
            texto.push_str(valor);
            if let Some(largura) = larguras.get(i) {
                let falta = largura - valor.chars().count();
                texto.extend(std::iter::repeat_n(' ', falta));
            }
        }
        writeln!(saida, "{texto}")?;
    }
    if resultado.truncado {
        writeln!(saida, "{}", aviso_corte(resultado))?;
    }
    Ok(())
}

/// O TSV, com o aviso de corte na saída de erro.
///
/// # Errors
///
/// A falha de escrita.
pub(crate) fn formatar_tsv(
    saida: &mut dyn Write,
    erro: &mut dyn Write,
    resultado: &Resultado,
) -> io::Result<()> {
    writeln!(saida, "{}", resultado.colunas.join("\t"))?;
    for linha in &resultado.linhas {
        let valores: Vec<String> = linha.iter().map(|v| escapar(v)).collect();
        writeln!(saida, "{}", valores.join("\t"))?;
    }
    if resultado.truncado {
        writeln!(erro, "{}", aviso_corte(resultado))?;
    }
    Ok(())
}

/// Cada registro numa linha só.
fn escapar(valor: &str) -> String {
    let mut saida = String::with_capacity(valor.len());
    for c in valor.chars() {
        match c {
            '\\' => saida.push_str("\\\\"),
            '\t' => saida.push_str("\\t"),
            '\n' => saida.push_str("\\n"),
            '\r' => saida.push_str("\\r"),
            c => saida.push(c),
        }
    }
    saida
}

fn aviso_corte(resultado: &Resultado) -> String {
    format!(
        "(resultado truncado em {} linhas; use --limite)",
        resultado.linhas.len()
    )
}

#[cfg(test)]
mod tests {
    use zap_historico::Resultado;

    use super::{formatar_tabela, formatar_tsv};

    fn resultado(linhas: &[&[&str]], truncado: bool) -> Resultado {
        Resultado {
            colunas: vec!["data".to_owned(), "texto".to_owned()],
            linhas: linhas
                .iter()
                .map(|l| l.iter().map(|v| (*v).to_owned()).collect())
                .collect(),
            truncado,
        }
    }

    #[test]
    fn formatar_tabela_e_tsv() {
        // A tabela e o TSV de um resultado truncado, com a tabela inteira conferida.
        let r = resultado(&[&["2026-09-27", "oi\ttudo\nbem"]], true);
        let mut tabela = Vec::new();
        formatar_tabela(&mut tabela, &r).expect("tabela");
        assert_eq!(
            String::from_utf8(tabela).expect("utf-8"),
            "data        texto\n2026-09-27  oi\\ttudo\\nbem\n(resultado truncado em 1 linhas; use --limite)\n"
        );
        let (mut tsv, mut erro) = (Vec::new(), Vec::new());
        formatar_tsv(&mut tsv, &mut erro, &r).expect("tsv");
        assert_eq!(
            String::from_utf8(tsv).expect("utf-8"),
            "data\ttexto\n2026-09-27\toi\\ttudo\\nbem\n"
        );
        assert_eq!(
            String::from_utf8(erro).expect("utf-8"),
            "(resultado truncado em 1 linhas; use --limite)\n"
        );
    }

    #[test]
    fn tabela_alinha_pela_contagem_de_caracteres() {
        let r = Resultado {
            colunas: vec!["nome".to_owned(), "n".to_owned(), "x".to_owned()],
            linhas: vec![
                vec!["Família".to_owned(), "12".to_owned(), "a\\b\r".to_owned()],
                vec!["Zé".to_owned(), String::new(), "fim".to_owned()],
            ],
            truncado: false,
        };
        let mut tabela = Vec::new();
        formatar_tabela(&mut tabela, &r).expect("tabela");
        assert_eq!(
            String::from_utf8(tabela).expect("utf-8"),
            "nome     n   x\nFamília  12  a\\\\b\\r\nZé           fim\n"
        );
    }
}
