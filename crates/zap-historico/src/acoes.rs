//! Ações sobre conversas e mensagens: estrela, limpar, apagar e temporárias.

use rusqlite::types::Value;
use rusqlite::{Connection, OptionalExtension, params, params_from_iter};

use zap_api::MensagemUI;

use crate::abertura::Historico;
use crate::erro::ErroHistorico;
use crate::interface::{consulta_mensagem, ler_mensagens, limite_sql, so_mencoes};

impl Historico {
    /// Marca ou desmarca a estrela de uma mensagem.
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::Sqlite`] quando a gravação falha.
    pub fn definir_mensagem_favorita(
        &self,
        conversa: &str,
        id: &str,
        sim: bool,
    ) -> Result<(), ErroHistorico> {
        self.conexao().execute(
            "UPDATE mensagens SET favorita = ? WHERE conversa = ? AND id = ?",
            params![sim, conversa, id],
        )?;
        Ok(())
    }

    /// Mensagens favoritas de todas as conversas, das mais recentes para as mais antigas (as
    /// apagadas para todos ficam de fora).
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::Sqlite`] quando a consulta falha.
    pub fn listar_favoritas(&self, limite: usize) -> Result<Vec<MensagemUI>, ErroHistorico> {
        let conexao = self.conexao();
        let lidas = ler_mensagens(
            &conexao,
            &format!(
                "{}
		WHERE m.favorita = 1 AND m.apagada = 0 ORDER BY m.em DESC, m.seq DESC LIMIT ?",
                consulta_mensagem()
            ),
            [limite_sql(limite)],
        )?;
        Ok(so_mencoes(&conexao, lidas))
    }

    /// Total de mensagens favoritas (a lista pode vir cortada no limite).
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::Sqlite`] quando a consulta falha.
    pub fn contar_favoritas(&self) -> Result<i64, ErroHistorico> {
        Ok(self.conexao().query_row(
            "SELECT count(*) FROM mensagens WHERE favorita = 1 AND apagada = 0",
            [],
            |l| l.get(0),
        )?)
    }

    /// Conversas do filtro "Favoritas" (o WhatsApp manda e recebe a lista inteira), em ordem de
    /// JID.
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::Sqlite`] quando a consulta falha.
    pub fn favoritas(&self) -> Result<Vec<String>, ErroHistorico> {
        let conexao = self.conexao();
        let mut comando =
            conexao.prepare("SELECT jid FROM conversas WHERE favorita = 1 ORDER BY jid")?;
        let jids = comando
            .query_map([], |l| l.get(0))?
            .collect::<Result<_, _>>()?;
        Ok(jids)
    }

    /// O "Limpar conversa" do WhatsApp: apaga as mensagens até `ate` (0 = todas), mantendo as
    /// favoritas, como a opção padrão do celular.
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::Sqlite`] quando a transação falha (nada é apagado).
    pub fn limpar_conversa(&self, conversa: &str, ate: i64) -> Result<(), ErroHistorico> {
        let (condicao, argumentos) = cond_ate(ate);
        let conexao = self.conexao();
        let transacao = conexao.unchecked_transaction()?;
        remover_mensagens(
            &transacao,
            conversa,
            &format!("{condicao} AND favorita = 0"),
            &argumentos,
        )?;
        transacao.commit()?;
        Ok(())
    }

    /// O "Apagar conversa": some com as mensagens até `ate` (0 = todas) e, se não sobrar
    /// nenhuma (uma pode ter chegado depois do pedido), com a própria conversa.
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::Sqlite`] quando a transação falha (nada é apagado).
    pub fn apagar_conversa(&self, conversa: &str, ate: i64) -> Result<(), ErroHistorico> {
        let (condicao, argumentos) = cond_ate(ate);
        let conexao = self.conexao();
        let transacao = conexao.unchecked_transaction()?;
        remover_mensagens(&transacao, conversa, condicao, &argumentos)?;
        transacao.execute(
            "DELETE FROM conversas WHERE jid = ?1
			AND NOT EXISTS (SELECT 1 FROM mensagens WHERE conversa = ?1)",
            [conversa],
        )?;
        transacao.commit()?;
        Ok(())
    }

    /// O "Apagar para mim": a mensagem some só deste aparelho e dos meus.
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::Sqlite`] quando a transação falha (nada é apagado).
    pub fn remover_mensagem(&self, conversa: &str, id: &str) -> Result<(), ErroHistorico> {
        let conexao = self.conexao();
        let transacao = conexao.unchecked_transaction()?;
        remover_mensagens(
            &transacao,
            conversa,
            "id = ?",
            &[Value::from(id.to_owned())],
        )?;
        transacao.commit()?;
        Ok(())
    }

    /// Grava o temporizador de mensagens temporárias (segundos; 0 desliga).
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::Sqlite`] quando a gravação falha.
    pub fn definir_temporarias(&self, jid: &str, segundos: u32) -> Result<(), ErroHistorico> {
        self.atualizar_conversa(jid, "temporarias = ?", vec![Value::from(segundos)])
    }

    /// Temporizador da conversa (0 = desligado ou conversa desconhecida).
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::Sqlite`] quando a consulta falha.
    pub fn temporarias_de(&self, jid: &str) -> Result<u32, ErroHistorico> {
        let segundos = self
            .conexao()
            .query_row(
                "SELECT temporarias FROM conversas WHERE jid = ?",
                [jid],
                |l| l.get(0),
            )
            .optional()?;
        Ok(segundos.unwrap_or(0))
    }
}

/// Apaga as mensagens da conversa que atendem `condicao`, com o que depende delas (reações,
/// votos, recibos e a fila do agente). O índice de busca sai pelo gatilho.
fn remover_mensagens(
    conexao: &Connection,
    conversa: &str,
    condicao: &str,
    argumentos: &[Value],
) -> Result<(), ErroHistorico> {
    let alvo =
        |coluna: &str| format!("SELECT {coluna} FROM mensagens WHERE conversa = ? AND {condicao}");
    let so_conversa: Vec<Value> = std::iter::once(Value::from(conversa.to_owned()))
        .chain(argumentos.iter().cloned())
        .collect();
    let com_conversa: Vec<Value> = std::iter::once(Value::from(conversa.to_owned()))
        .chain(so_conversa.iter().cloned())
        .collect();
    let passos = [
        (
            format!(
                "DELETE FROM reacoes WHERE conversa = ? AND mensagem_id IN ({})",
                alvo("id")
            ),
            &com_conversa,
        ),
        (
            format!(
                "DELETE FROM votos WHERE conversa = ? AND enquete_id IN ({})",
                alvo("id")
            ),
            &com_conversa,
        ),
        (
            format!(
                "DELETE FROM recibos WHERE conversa = ? AND mensagem IN ({})",
                alvo("id")
            ),
            &com_conversa,
        ),
        (
            format!("DELETE FROM agente_entradas WHERE seq IN ({})", alvo("seq")),
            &so_conversa,
        ),
        (
            format!("DELETE FROM mensagens WHERE conversa = ? AND {condicao}"),
            &so_conversa,
        ),
    ];
    for (comando, valores) in passos {
        conexao.execute(&comando, params_from_iter(valores.iter()))?;
    }
    Ok(())
}

/// Limita às mensagens até o horário `ate` (0 = todas): o que chegou depois do pedido fica.
fn cond_ate(ate: i64) -> (&'static str, Vec<Value>) {
    if ate <= 0 {
        ("1 = 1", Vec::new())
    } else {
        ("em <= ?", vec![Value::from(ate)])
    }
}
