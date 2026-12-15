//! Consulta livre ao histórico (`zap sql`), com o resultado em texto.

use rusqlite::fallible_iterator::FallibleIterator as _;
use rusqlite::types::ValueRef;
use rusqlite::{Batch, Row};

use crate::abertura::Historico;
use crate::erro::ErroHistorico;

/// Resultado de [`Historico::consultar`]: colunas, linhas em texto e se o limite cortou linhas.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Resultado {
    pub colunas: Vec<String>,
    pub linhas: Vec<Vec<String>>,
    pub truncado: bool,
}

impl Historico {
    /// Executa a consulta e devolve no máximo `limite` linhas, cada valor como texto: nulo vira
    /// vazio, número fica em decimal e blob vira texto.
    ///
    /// Com vários comandos (`a; b`), cada um roda até a primeira linha, na ordem, antes de o
    /// seguinte ser preparado (o comando pode usar a tabela que o anterior criou), e as linhas que
    /// voltam são as do último. Comando vazio (`;;`) e só comentário não contam, inclusive um
    /// comentário depois do último comando; sem comando nenhum, o resultado vem vazio.
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::Sqlite`] quando um comando não prepara ou falha (inclusive escrita numa
    /// conexão de leitura).
    pub fn consultar(&self, consulta: &str, limite: usize) -> Result<Resultado, ErroHistorico> {
        let conexao = self.conexao();
        let mut lote = Batch::new(&conexao, consulta);
        let Some(mut comando) = lote.next()? else {
            return Ok(Resultado::default());
        };
        loop {
            let colunas: Vec<String> = comando.column_names().map(str::to_owned).collect();
            let total = colunas.len();
            let mut linhas_sql = comando.raw_query();
            // O primeiro passo executa o comando, mesmo que ele não seja o último.
            let primeira = linhas_sql
                .next()?
                .map(|linha| valores(linha, total))
                .transpose()?;
            if let Some(proximo) = lote.next()? {
                drop(linhas_sql);
                comando = proximo;
                continue;
            }
            let mut resultado = Resultado {
                colunas,
                ..Resultado::default()
            };
            let mut proxima = primeira;
            while let Some(linha) = proxima {
                if resultado.linhas.len() >= limite {
                    resultado.truncado = true;
                    break;
                }
                resultado.linhas.push(linha);
                proxima = linhas_sql
                    .next()?
                    .map(|linha| valores(linha, total))
                    .transpose()?;
            }
            return Ok(resultado);
        }
    }
}

/// Os valores da linha, em texto.
fn valores(linha: &Row<'_>, total: usize) -> rusqlite::Result<Vec<String>> {
    (0..total)
        .map(|i| linha.get_ref(i).map(para_texto))
        .collect()
}

/// O valor em texto; real sai sem expoente e com o mínimo de dígitos.
fn para_texto(valor: ValueRef<'_>) -> String {
    match valor {
        ValueRef::Null => String::new(),
        ValueRef::Integer(n) => n.to_string(),
        ValueRef::Real(r) => r.to_string(),
        ValueRef::Text(t) | ValueRef::Blob(t) => String::from_utf8_lossy(t).into_owned(),
    }
}
