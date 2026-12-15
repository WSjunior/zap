//! Conversa direta pelo `@lid` guardada no telefone.
//!
//! O WhatsApp passou a endereçar conversas diretas pelo `@lid`. O histórico guarda a conversa
//! sempre no telefone: sem isso a mesma pessoa aparece duas vezes na lista.

use rusqlite::params;

use crate::abertura::Historico;
use crate::erro::ErroHistorico;
use crate::gravacao::numero_do_lid_em;

impl Historico {
    /// O telefone de um `@lid` pela agenda ou pela conversa (vazio quando não sabe).
    pub fn numero_do_lid(&self, lid: &str) -> String {
        numero_do_lid_em(&self.conexao(), lid)
    }

    /// Junta cada conversa direta pelo `@lid` de número conhecido com a do telefone: mensagens,
    /// reações, votos e agendamentos vão para o telefone; do estado da conversa vale o do
    /// telefone, e o do `@lid` só completa o que faltar. Devolve quantas juntou.
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::Sqlite`] quando uma consulta ou transação falha; as conversas juntadas
    /// antes da falha ficam juntadas.
    pub fn unificar_conversas_lid(&self) -> Result<usize, ErroHistorico> {
        let conexao = self.conexao();
        let pares: Vec<(String, String)> = {
            let mut comando = conexao.prepare(
                "SELECT c.jid, COALESCE(NULLIF(c.numero, ''), ct.numero)
		FROM conversas c LEFT JOIN contatos ct ON ct.jid = c.jid
		WHERE c.jid LIKE '%@lid' AND COALESCE(NULLIF(c.numero, ''), ct.numero, '') <> ''",
            )?;
            comando
                .query_map([], |l| Ok((l.get(0)?, l.get(1)?)))?
                .collect::<Result<_, _>>()?
        };
        for (lid, numero) in &pares {
            let pn = format!("{numero}@s.whatsapp.net");
            let transacao = conexao.unchecked_transaction()?;
            transacao.execute(
                "INSERT OR IGNORE INTO conversas (jid, tipo, numero) VALUES (?, 'direta', ?)",
                params![pn, numero],
            )?;
            transacao.execute(
                "UPDATE conversas SET
			ultima_em = MAX(COALESCE(ultima_em, 0), COALESCE((SELECT ultima_em FROM conversas WHERE jid = ?1), 0)),
			lida_ate = MAX(lida_ate, (SELECT lida_ate FROM conversas WHERE jid = ?1)),
			fixada_em = COALESCE(fixada_em, (SELECT fixada_em FROM conversas WHERE jid = ?1)),
			silenciada_ate = COALESCE(NULLIF(silenciada_ate, 0), (SELECT silenciada_ate FROM conversas WHERE jid = ?1)),
			favorita = MAX(favorita, (SELECT favorita FROM conversas WHERE jid = ?1)),
			numero = COALESCE(NULLIF(numero, ''), ?3)
			WHERE jid = ?2",
                params![lid, pn, numero],
            )?;
            for (consulta, novo) in [
                (
                    "UPDATE OR IGNORE mensagens SET conversa = ?1 WHERE conversa = ?2",
                    true,
                ),
                (
                    "UPDATE OR IGNORE chamadas SET conversa = ?1 WHERE conversa = ?2",
                    true,
                ),
                ("DELETE FROM mensagens WHERE conversa = ?1", false),
                (
                    "UPDATE OR IGNORE reacoes SET conversa = ?1 WHERE conversa = ?2",
                    true,
                ),
                ("DELETE FROM reacoes WHERE conversa = ?1", false),
                (
                    "UPDATE OR IGNORE votos SET conversa = ?1 WHERE conversa = ?2",
                    true,
                ),
                ("DELETE FROM votos WHERE conversa = ?1", false),
                (
                    "UPDATE agendamentos SET conversa = ?1 WHERE conversa = ?2",
                    true,
                ),
                ("DELETE FROM conversas WHERE jid = ?1", false),
            ] {
                if novo {
                    transacao.execute(consulta, params![pn, lid])?;
                } else {
                    transacao.execute(consulta, params![lid])?;
                }
            }
            transacao.commit()?;
        }
        Ok(pares.len())
    }
}
