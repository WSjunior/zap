//! Automação da conta guardada em `meta`.

use rusqlite::{Connection, params};

use zap_api::Automacao;
use zap_regras::contas;

use crate::abertura::Historico;
use crate::erro::ErroHistorico;
use crate::estado::{definir_meta_em, meta_em};
use crate::gravacao::{identidade_em, tipo_do_jid};
use crate::json;

/// Chave da automação em `meta`.
const CHAVE_AUTOMACAO: &str = "automacao";

impl Historico {
    /// A automação gravada, já normalizada; sem gravação, a padrão (tudo desligado).
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::Json`] ou [`ErroHistorico::Contas`] quando a gravada é inválida, e
    /// [`ErroHistorico::Sqlite`] quando a leitura falha.
    pub fn automacao(&self) -> Result<Automacao, ErroHistorico> {
        automacao_em(&self.conexao())
    }

    /// Normaliza e grava a automação.
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::Contas`] quando uma lista tem item inválido e [`ErroHistorico::Sqlite`]
    /// quando a gravação falha.
    pub fn salvar_automacao(&self, automacao: &Automacao) -> Result<(), ErroHistorico> {
        let automacao = contas::normalizar_automacao(automacao.clone())?;
        let texto = serde_json::to_string(&automacao)?;
        definir_meta_em(&self.conexao(), CHAVE_AUTOMACAO, &texto)
    }

    /// Aplica a automação a uma conversa antes de publicar a mensagem nova: quando ela manda
    /// arquivar, arquiva, silencia para sempre e desafixa. Devolve se restringiu.
    ///
    /// # Errors
    ///
    /// Os de [`Historico::automacao`], e [`ErroHistorico::Sqlite`] quando a gravação falha.
    pub fn restringir_conversa(&self, jid: &str) -> Result<bool, ErroHistorico> {
        restringir_conversa_em(&self.conexao(), jid)
    }
}

/// O [`Historico::restringir_conversa`] pela conexão (ou transação) de quem chama.
pub(crate) fn restringir_conversa_em(
    conexao: &Connection,
    jid: &str,
) -> Result<bool, ErroHistorico> {
    let automacao = automacao_em(conexao)?;
    let identidade = identidade_em(conexao, jid);
    if tipo_do_jid(jid) == "outro" || !contas::arquivar(&automacao, &identidade) {
        return Ok(false);
    }
    conexao.execute(
        "UPDATE conversas SET arquivada=1, silenciada_ate=-1, fixada_em=NULL WHERE jid=?",
        params![jid],
    )?;
    Ok(true)
}

/// A automação lida pela conexão (ou transação) de quem chama.
pub(crate) fn automacao_em(conexao: &Connection) -> Result<Automacao, ErroHistorico> {
    let texto = meta_em(conexao, CHAVE_AUTOMACAO)?;
    if texto.is_empty() {
        return Ok(Automacao::default());
    }
    let automacao: Automacao = json::ler(&texto)?;
    Ok(contas::normalizar_automacao(automacao)?)
}
