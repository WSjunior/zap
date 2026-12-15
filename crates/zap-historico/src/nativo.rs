//! Recibos por participante, status, canais e "só admins".

use std::collections::HashMap;

use rusqlite::types::Value;
use rusqlite::{Connection, OptionalExtension, params};

use zap_api::{Recibo, ResumoConversa, StatusContato};

use crate::abertura::Historico;
use crate::erro::ErroHistorico;
use crate::estado::foto_de_em;
use crate::gravacao::identidade_em;
use crate::interface::{consulta_mensagem, ler_mensagens, limite_sql, listar_resumos, so_mencoes};

/// Conversa em que o WhatsApp entrega os status (stories) dos contatos.
pub const CONVERSA_STATUS: &str = "status@broadcast";

/// Mais status lidos de uma vez: protege a consulta de uma enxurrada num dia só (os mais novos
/// ficam).
const LIMITE_STATUS: usize = 2000;

impl Historico {
    /// Grava o recibo do participante para as mensagens, sem rebaixar o estado: só troca (e
    /// atualiza o horário) quando o novo estado vale mais que o guardado (a entrega pode chegar
    /// depois da leitura).
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::EstadoReciboDesconhecido`] quando o estado não é `entregue`, `lida` nem
    /// `tocada`; [`ErroHistorico::Sqlite`] quando a transação falha (nada é gravado).
    pub fn salvar_recibo(
        &self,
        conversa: &str,
        ids: &[String],
        participante: &str,
        estado: &str,
        em: i64,
    ) -> Result<(), ErroHistorico> {
        if !matches!(estado, "entregue" | "lida" | "tocada") {
            return Err(ErroHistorico::EstadoReciboDesconhecido(estado.to_owned()));
        }
        let conexao = self.conexao();
        let transacao = conexao.unchecked_transaction()?;
        let comando = format!(
            "
				INSERT INTO recibos (conversa, mensagem, participante, estado, em) VALUES (?, ?, ?, ?, ?)
				ON CONFLICT(conversa, mensagem, participante) DO UPDATE SET estado = excluded.estado, em = excluded.em
				WHERE {} > {}",
            expr_ordem_recibo("excluded.estado"),
            expr_ordem_recibo("recibos.estado")
        );
        let mut inserir = transacao.prepare(&comando)?;
        for id in ids {
            inserir.execute(params![conversa, id, participante, estado, em])?;
        }
        drop(inserir);
        transacao.commit()?;
        Ok(())
    }

    /// O estado das mensagens minhas do grupo pelos recibos dos membros, como no celular:
    /// "entregue" quando todos os membros receberam e "lida" quando todos leram ou ouviram. Sem a
    /// contagem de membros do grupo nada muda. Devolve as mensagens que mudaram, com o estado novo.
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::Sqlite`] quando a consulta ou a gravação falha.
    pub fn estado_pelos_recibos(
        &self,
        conversa: &str,
        ids: &[String],
    ) -> Result<Vec<(String, &'static str)>, ErroHistorico> {
        let membros: i64 = self
            .conexao()
            .query_row(
                "SELECT membros FROM conversas WHERE jid = ?",
                [conversa],
                |l| l.get(0),
            )
            .optional()?
            .unwrap_or(0);
        let mut mudaram = Vec::new();
        if membros == 0 {
            return Ok(mudaram);
        }
        for id in ids {
            let (recebidos, lidos): (i64, i64) = self.conexao().query_row(
                "SELECT count(*), COALESCE(SUM(estado IN ('lida', 'tocada')), 0) FROM recibos
		WHERE conversa = ? AND mensagem = ?",
                params![conversa, id],
                |l| Ok((l.get(0)?, l.get(1)?)),
            )?;
            let estado = if lidos >= membros {
                "lida"
            } else if recebidos >= membros {
                "entregue"
            } else {
                continue;
            };
            let antes = self.estado_da_mensagem(conversa, id)?;
            self.atualizar_estado(conversa, std::slice::from_ref(id), estado)?;
            if self.estado_da_mensagem(conversa, id)? != antes {
                mudaram.push((id.clone(), estado));
            }
        }
        Ok(mudaram)
    }

    fn estado_da_mensagem(
        &self,
        conversa: &str,
        id: &str,
    ) -> Result<Option<String>, ErroHistorico> {
        Ok(self
            .conexao()
            .query_row(
                "SELECT estado FROM mensagens WHERE conversa = ? AND id = ?",
                params![conversa, id],
                |l| l.get(0),
            )
            .optional()?
            .flatten())
    }

    /// Recibos da mensagem, do mais antigo para o mais recente, com o nome do participante pelas
    /// mesmas regras do autor das mensagens (agenda do telefone primeiro).
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::Sqlite`] quando a consulta falha.
    pub fn listar_recibos(&self, conversa: &str, id: &str) -> Result<Vec<Recibo>, ErroHistorico> {
        let conexao = self.conexao();
        let mut comando = conexao.prepare(
            "
		SELECT r.participante, COALESCE(pn.nome, ct.nome, ct.numero,
			substr(r.participante, 1, instr(r.participante, '@') - 1), 'Desconhecido'), r.estado, r.em
		FROM recibos r
		LEFT JOIN contatos ct ON ct.jid = r.participante
		LEFT JOIN contatos pn ON pn.jid = ct.numero || '@s.whatsapp.net'
		WHERE r.conversa = ? AND r.mensagem = ?
		ORDER BY r.em, r.participante",
        )?;
        let recibos = comando
            .query_map(params![conversa, id], |l| {
                Ok(Recibo {
                    participante: l.get(0)?,
                    nome: l.get(1)?,
                    estado: l.get(2)?,
                    em: l.get(3)?,
                })
            })?
            .collect::<Result<_, _>>()?;
        Ok(recibos)
    }

    /// Status publicados desde `desde` (segundos Unix), agrupados por autor: os autores com o
    /// status mais recente primeiro e, dentro de cada um, os status na ordem em que o WhatsApp os
    /// exibe (do mais antigo para o mais recente). O `@lid` do autor vira o telefone quando a
    /// agenda o conhece, juntando os dois endereços da mesma pessoa. Os apagados ficam de fora.
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::Sqlite`] quando a consulta falha.
    pub fn listar_status(&self, desde: i64) -> Result<Vec<StatusContato>, ErroHistorico> {
        listar_status_em(&self.conexao(), desde, LIMITE_STATUS)
    }

    /// Canais (newsletters) seguidos, com o de mensagem mais recente primeiro; os que ainda não
    /// têm mensagem gravada também aparecem.
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::Sqlite`] quando a consulta falha.
    pub fn listar_canais(&self) -> Result<Vec<ResumoConversa>, ErroHistorico> {
        listar_resumos(
            &self.conexao(),
            "
		WHERE c.jid LIKE '%@newsletter'
		ORDER BY COALESCE(c.ultima_em, 0) DESC, c.jid",
            [],
        )
    }

    /// Grava se só os admins enviam mensagens no grupo.
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::Sqlite`] quando a gravação falha.
    pub fn definir_so_admins(&self, jid: &str, sim: bool) -> Result<(), ErroHistorico> {
        self.atualizar_conversa(jid, "so_admins = ?", vec![Value::from(sim)])
    }
}

/// A ordem dos estados de recibo em SQL: um recibo nunca volta para um estado menor.
fn expr_ordem_recibo(coluna: &str) -> String {
    format!(
        "CASE {coluna} WHEN 'entregue' THEN 1 WHEN 'lida' THEN 2 WHEN 'tocada' THEN 3 ELSE 0 END"
    )
}

fn listar_status_em(
    conexao: &Connection,
    desde: i64,
    limite: usize,
) -> Result<Vec<StatusContato>, ErroHistorico> {
    let lidas = ler_mensagens(
        conexao,
        &format!(
            "{}
		WHERE m.conversa = ? AND m.em >= ? AND m.apagada = 0
		ORDER BY m.em DESC, m.seq DESC LIMIT ?",
            consulta_mensagem()
        ),
        params![CONVERSA_STATUS, desde, limite_sql(limite)],
    )?;
    let mut mensagens = so_mencoes(conexao, lidas);
    // O limite corta pelos mais novos; a exibição vai do mais antigo para o mais recente.
    mensagens.reverse();
    let mut por_autor: HashMap<String, usize> = HashMap::new();
    let mut contatos: Vec<StatusContato> = Vec::new();
    // Os autores se repetem: cada remetente custa uma consulta só.
    let mut identidades: HashMap<String, String> = HashMap::new();
    for mensagem in mensagens {
        let jid = identidades
            .entry(mensagem.remetente.clone())
            .or_insert_with(|| identidade_em(conexao, &mensagem.remetente))
            .clone();
        let indice = if let Some(&indice) = por_autor.get(&jid) {
            indice
        } else {
            contatos.push(StatusContato {
                jid: jid.clone(),
                nome: mensagem.autor.clone(),
                ..StatusContato::default()
            });
            por_autor.insert(jid, contatos.len() - 1);
            contatos.len() - 1
        };
        let contato = &mut contatos[indice];
        contato.ultima_em = mensagem.em;
        contato.mensagens.push(mensagem);
    }
    for contato in &mut contatos {
        let lid = contato
            .mensagens
            .first()
            .map(|m| m.remetente.clone())
            .unwrap_or_default();
        contato.foto_id = foto_do_autor(conexao, &[&contato.jid, &lid]);
    }
    contatos.sort_by_key(|c| std::cmp::Reverse(c.ultima_em));
    Ok(contatos)
}

/// A foto guardada pelo telefone e, se não houver, pelo `@lid`.
fn foto_do_autor(conexao: &Connection, jids: &[&str]) -> String {
    jids.iter()
        .find_map(|jid| match foto_de_em(conexao, jid) {
            Ok((id, _)) if !id.is_empty() => Some(id),
            _ => None,
        })
        .unwrap_or_default()
}

#[cfg(test)]
mod tests {
    use crate::Historico;
    use crate::chave::Chave;
    use crate::gravacao::Mensagem;

    use super::{CONVERSA_STATUS, listar_status_em};

    /// Com mais status que o limite, a lista fica com os mais novos; o limite é parâmetro da
    /// função interna.
    #[test]
    fn listar_status_no_limite_fica_com_os_mais_novos() {
        let pasta = tempfile::tempdir().expect("pasta temporária");
        let db = Historico::abrir(
            &pasta.path().join("historico.db"),
            &Chave::de_bytes([0x5a; 32]),
        )
        .expect("abrir");
        for (id, em) in [("V1", 1000), ("V2", 1100), ("V3", 1200)] {
            let status = Mensagem {
                conversa: CONVERSA_STATUS.to_owned(),
                id: id.to_owned(),
                remetente: "222@lid".to_owned(),
                em,
                tipo: "texto".to_owned(),
                texto: format!("status {id}"),
                ..Mensagem::default()
            };
            db.salvar_mensagem(&status).expect("salvar");
        }
        let cs = listar_status_em(&db.conexao(), 900, 2).expect("status");
        assert_eq!(
            cs.len(),
            1,
            "no limite, os mais novos ficam (em ordem de exibição): {cs:?}"
        );
        let ids: Vec<&str> = cs[0].mensagens.iter().map(|m| m.id.as_str()).collect();
        assert_eq!(
            ids,
            ["V2", "V3"],
            "no limite, os mais novos ficam (em ordem de exibição)"
        );
        assert_eq!(
            cs[0].ultima_em, 1200,
            "no limite, os mais novos ficam (em ordem de exibição)"
        );
    }
}
