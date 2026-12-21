//! Gravação de conversas, contatos e mensagens, e os destinos conhecidos.

use rusqlite::types::Value;
use rusqlite::{Connection, OptionalExtension, params};

use zap_api::Contato;
use zap_regras::agente::Politica;

use crate::abertura::Historico;
use crate::agente::enfileirar_conversa_em;
use crate::automacao::restringir_conversa_em;
use crate::erro::ErroHistorico;
use crate::estado::{atualizar_conversa_em, meta_em};

/// Conversa a gravar. Campo vazio não apaga o valor já gravado; `tipo` vazio vem do JID.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Conversa {
    pub jid: String,
    pub nome: String,
    /// "direta", "grupo" ou "outro".
    pub tipo: String,
    pub numero: String,
}

/// Mensagem a gravar. Texto vazio grava nulo.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Mensagem {
    pub conversa: String,
    pub id: String,
    pub remetente: String,
    pub de_mim: bool,
    /// Segundos Unix.
    pub em: i64,
    pub tipo: String,
    pub texto: String,
    pub cita_id: String,
    /// Estado de entrega das mensagens minhas: enviada, entregue, lida ou erro.
    pub estado: String,
    /// O `wa::Message` serializado, quando a mensagem não é texto simples.
    pub bruto: Vec<u8>,
}

/// Classifica a conversa pelo servidor do JID: "grupo", "direta" (telefone ou `@lid`) ou "outro".
pub fn tipo_do_jid(jid: &str) -> &'static str {
    if jid.ends_with("@g.us") {
        "grupo"
    } else if jid.ends_with("@s.whatsapp.net") || jid.ends_with("@lid") {
        "direta"
    } else {
        "outro"
    }
}

impl Historico {
    /// Insere ou atualiza a conversa; nome e número vazios não apagam os gravados.
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::Sqlite`] quando a gravação falha.
    pub fn salvar_conversa(&self, conversa: &Conversa) -> Result<(), ErroHistorico> {
        let tipo = if conversa.tipo.is_empty() {
            tipo_do_jid(&conversa.jid)
        } else {
            conversa.tipo.as_str()
        };
        self.conexao().execute(
            "INSERT INTO conversas (jid, nome, tipo, numero) VALUES (?, ?, ?, ?)
		ON CONFLICT(jid) DO UPDATE SET
			nome   = COALESCE(excluded.nome, conversas.nome),
			numero = COALESCE(excluded.numero, conversas.numero)",
            params![
                conversa.jid,
                vazio_para_nulo(&conversa.nome),
                tipo,
                vazio_para_nulo(&conversa.numero)
            ],
        )?;
        Ok(())
    }

    /// Insere ou atualiza o contato. Sem `sobrescrever_nome`, o nome só é gravado se ainda não
    /// houver um (o push name não substitui o nome da agenda).
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::Sqlite`] quando a gravação falha.
    pub fn salvar_contato(
        &self,
        contato: &Contato,
        sobrescrever_nome: bool,
    ) -> Result<(), ErroHistorico> {
        let consulta = if sobrescrever_nome {
            "INSERT INTO contatos (jid, numero, nome) VALUES (?, ?, ?)
		ON CONFLICT(jid) DO UPDATE SET
			numero = COALESCE(excluded.numero, contatos.numero),
			nome   = COALESCE(excluded.nome, contatos.nome)"
        } else {
            "INSERT INTO contatos (jid, numero, nome) VALUES (?, ?, ?)
		ON CONFLICT(jid) DO UPDATE SET
			numero = COALESCE(excluded.numero, contatos.numero),
			nome   = COALESCE(contatos.nome, excluded.nome)"
        };
        self.conexao().execute(
            consulta,
            params![
                contato.jid,
                vazio_para_nulo(&contato.numero),
                vazio_para_nulo(&contato.nome)
            ],
        )?;
        Ok(())
    }

    /// Grava a mensagem (repetida pela chave conversa e `id` é ignorada) e atualiza a conversa.
    /// Devolve se inseriu de fato.
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::Sqlite`] quando a transação falha.
    pub fn salvar_mensagem(&self, mensagem: &Mensagem) -> Result<bool, ErroHistorico> {
        self.salvar_lote(std::slice::from_ref(mensagem), None)
            .map(|inseridas| inseridas.first().copied().unwrap_or(false))
    }

    /// Como [`Historico::salvar_mensagem`], para mensagem recebida ao vivo numa conta de agente:
    /// a de outra pessoa, inserida de fato, de conversa direta que `politica` autoriza, entra na
    /// fila do agente.
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::Sqlite`] quando a transação falha.
    pub fn salvar_mensagem_nova(
        &self,
        mensagem: &Mensagem,
        politica: &Politica,
    ) -> Result<bool, ErroHistorico> {
        self.salvar_lote(std::slice::from_ref(mensagem), Some(politica))
            .map(|inseridas| inseridas.first().copied().unwrap_or(false))
    }

    /// Grava um lote numa transação só, na ordem da fatia, e devolve, para cada mensagem, se ela
    /// foi inserida de fato. Com a `fila` de uma conta de agente, cada uma segue a regra de
    /// [`Historico::salvar_mensagem_nova`]; sem, a de [`Historico::salvar_mensagem`]. Uma falha
    /// desfaz o lote inteiro.
    ///
    /// # Errors
    ///
    /// Os de [`Historico::salvar_mensagem_nova`].
    pub fn salvar_lote(
        &self,
        lote: &[Mensagem],
        fila: Option<&Politica>,
    ) -> Result<Vec<bool>, ErroHistorico> {
        let conexao = self.conexao();
        let transacao = conexao.unchecked_transaction()?;
        let mut inseridas = Vec::with_capacity(lote.len());
        for mensagem in lote {
            inseridas.push(salvar_mensagem_em(&transacao, mensagem, fila)?);
        }
        transacao.commit()?;
        Ok(inseridas)
    }

    /// Grava um lote recebido ao vivo como [`Historico::salvar_lote`] com a `fila` e, na mesma
    /// transação, aplica a cada mensagem inserida de fato as regras do WhatsApp para mensagem
    /// nova: a restrição da automação ([`Historico::restringir_conversa`]); a minha marca a
    /// conversa como lida até ela (responder pelo celular lê a conversa); a de outra pessoa
    /// desarquiva a conversa não restrita quando a meta `desarquivar_ao_receber` vale "1".
    /// Reentrega não reaplica as regras, e uma falha delas desfaz o lote inteiro.
    ///
    /// # Errors
    ///
    /// Os de [`Historico::salvar_mensagem_nova`] e os de [`Historico::restringir_conversa`].
    pub fn salvar_lote_ao_vivo(
        &self,
        lote: &[Mensagem],
        fila: Option<&Politica>,
    ) -> Result<Vec<bool>, ErroHistorico> {
        let conexao = self.conexao();
        let transacao = conexao.unchecked_transaction()?;
        let mut desarquivar: Option<bool> = None;
        let mut inseridas = Vec::with_capacity(lote.len());
        for mensagem in lote {
            let inserida = salvar_mensagem_em(&transacao, mensagem, fila)?;
            if inserida {
                regras_de_mensagem_nova(&transacao, mensagem, &mut desarquivar)?;
            }
            inseridas.push(inserida);
        }
        transacao.commit()?;
        Ok(inseridas)
    }

    /// Destinos conhecidos: primeiro as conversas (as mais recentes antes), depois os contatos
    /// com nome que não têm conversa. A ordem decide quem vence em duplicidade.
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::Sqlite`] quando a consulta falha.
    pub fn candidatos(&self) -> Result<Vec<Contato>, ErroHistorico> {
        candidatos_em(&self.conexao())
    }

    /// JIDs `@lid` (contatos e conversas) ainda sem telefone, em ordem alfabética.
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::Sqlite`] quando a consulta falha.
    pub fn lids_sem_numero(&self) -> Result<Vec<String>, ErroHistorico> {
        let conexao = self.conexao();
        let mut comando = conexao.prepare(
            "SELECT jid FROM contatos WHERE jid LIKE '%@lid' AND (numero IS NULL OR numero = '')
		UNION
		SELECT jid FROM conversas WHERE jid LIKE '%@lid' AND (numero IS NULL OR numero = '')
		ORDER BY jid",
        )?;
        let jids = comando
            .query_map([], |linha| linha.get(0))?
            .collect::<Result<_, _>>()?;
        Ok(jids)
    }

    /// Grava o telefone de um JID nas linhas que já existem (não cria conversa).
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::Sqlite`] quando a gravação falha.
    pub fn definir_numero(&self, jid: &str, numero: &str) -> Result<(), ErroHistorico> {
        let conexao = self.conexao();
        conexao.execute(
            "UPDATE contatos SET numero = ? WHERE jid = ?",
            params![numero, jid],
        )?;
        conexao.execute(
            "UPDATE conversas SET numero = ? WHERE jid = ?",
            params![numero, jid],
        )?;
        Ok(())
    }
}

/// Texto vazio grava nulo.
pub(crate) fn vazio_para_nulo(texto: &str) -> Option<&str> {
    (!texto.is_empty()).then_some(texto)
}

/// Grava uma mensagem dentro da transação de quem chama. Com a `fila` de uma conta de agente, a
/// mensagem inserida de fato passa pela regra de [`enfileirar_conversa_em`].
pub(crate) fn salvar_mensagem_em(
    conexao: &Connection,
    m: &Mensagem,
    fila: Option<&Politica>,
) -> Result<bool, ErroHistorico> {
    let bruto = (!m.bruto.is_empty()).then_some(m.bruto.as_slice());
    let inseridas = conexao.execute(
        "INSERT INTO mensagens (conversa, id, remetente, de_mim, em, tipo, texto, cita_id, estado, bruto)
		VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?)
		ON CONFLICT(conversa, id) DO NOTHING",
        params![
            m.conversa,
            m.id,
            vazio_para_nulo(&m.remetente),
            m.de_mim,
            m.em,
            m.tipo,
            vazio_para_nulo(&m.texto),
            vazio_para_nulo(&m.cita_id),
            vazio_para_nulo(&m.estado),
            bruto
        ],
    )?;
    conexao.execute(
        "INSERT INTO conversas (jid, tipo, ultima_em) VALUES (?, ?, ?)
		ON CONFLICT(jid) DO UPDATE SET ultima_em = MAX(COALESCE(conversas.ultima_em, 0), excluded.ultima_em)",
        params![m.conversa, tipo_do_jid(&m.conversa), m.em],
    )?;
    if let Some(politica) = fila.filter(|_| inseridas > 0) {
        enfileirar_conversa_em(conexao, politica, m)?;
    }
    Ok(inseridas > 0)
}

/// As regras de [`Historico::salvar_lote_ao_vivo`] para uma mensagem inserida.
fn regras_de_mensagem_nova(
    conexao: &Connection,
    m: &Mensagem,
    desarquivar: &mut Option<bool>,
) -> Result<(), ErroHistorico> {
    let restrita = restringir_conversa_em(conexao, &m.conversa)?;
    if m.de_mim {
        atualizar_conversa_em(
            conexao,
            &m.conversa,
            "lida_ate = MAX(lida_ate, ?)",
            vec![Value::from(m.em)],
        )
    } else if !restrita && desarquivar_ao_receber(conexao, desarquivar)? {
        atualizar_conversa_em(
            conexao,
            &m.conversa,
            "arquivada = ?",
            vec![Value::from(false)],
        )
    } else {
        Ok(())
    }
}

/// A meta `desarquivar_ao_receber`, lida uma vez por lote e guardada em `guardada`.
fn desarquivar_ao_receber(
    conexao: &Connection,
    guardada: &mut Option<bool>,
) -> Result<bool, ErroHistorico> {
    if let Some(valor) = *guardada {
        return Ok(valor);
    }
    let valor = meta_em(conexao, "desarquivar_ao_receber")? == "1";
    *guardada = Some(valor);
    Ok(valor)
}

pub(crate) fn candidatos_em(conexao: &Connection) -> Result<Vec<Contato>, ErroHistorico> {
    let mut comando = conexao.prepare(
        "SELECT jid, nome, numero, participantes FROM (
			SELECT c.jid, COALESCE(c.nome_conversa, pn.nome, cn.nome, '') AS nome, c.numero, c.participantes, 0 AS ordem, c.recencia FROM (
				SELECT c.jid, c.nome AS nome_conversa,
				       -- `membros` conta só os outros (0 = não se sabe); o grupo tem também a conta.
				       CASE WHEN c.membros > 0 THEN c.membros + 1 ELSE 0 END AS participantes,
				       COALESCE(c.numero, ct.numero,
				                CASE WHEN c.jid LIKE '%@s.whatsapp.net' THEN substr(c.jid, 1, instr(c.jid, '@') - 1) END,
				                '') AS numero,
				       COALESCE(c.ultima_em, 0) AS recencia
				FROM conversas c LEFT JOIN contatos ct ON ct.jid = c.jid
			) AS c
			-- Nome da agenda fica no JID do telefone; o contato @lid só tem o push name.
			LEFT JOIN contatos pn ON pn.jid = c.numero || '@s.whatsapp.net'
			LEFT JOIN contatos cn ON cn.jid = c.jid
			UNION ALL
			SELECT ct.jid, ct.nome, ct.numero, 0, 1, 0
			FROM contatos ct
			WHERE ct.jid LIKE '%@s.whatsapp.net' AND ct.numero IS NOT NULL AND ct.numero <> ''
			  AND ct.nome IS NOT NULL AND ct.nome <> ''
		) ORDER BY ordem, recencia DESC",
    )?;
    let contatos = comando
        .query_map([], |linha| {
            Ok(Contato {
                jid: linha.get(0)?,
                nome: linha.get(1)?,
                numero: linha.get(2)?,
                participantes: linha.get(3)?,
            })
        })?
        .collect::<Result<_, _>>()?;
    Ok(contatos)
}

/// O telefone de um `@lid` pela agenda ou pela conversa (vazio quando não sabe).
pub(crate) fn numero_do_lid_em(conexao: &Connection, lid: &str) -> String {
    conexao
        .query_row(
            "SELECT COALESCE(
		(SELECT NULLIF(numero, '') FROM contatos WHERE jid = ?1),
		(SELECT NULLIF(numero, '') FROM conversas WHERE jid = ?1))",
            [lid],
            |linha| linha.get::<_, Option<String>>(0),
        )
        .optional()
        .ok()
        .flatten()
        .flatten()
        .unwrap_or_default()
}

/// O JID pelo telefone quando o número é conhecido ([`numero_do_lid_em`]); senão, o próprio JID.
pub(crate) fn identidade_em(conexao: &Connection, jid: &str) -> String {
    let numero = numero_do_lid_em(conexao, jid);
    if numero.is_empty() {
        jid.to_owned()
    } else {
        format!("{numero}@s.whatsapp.net")
    }
}
