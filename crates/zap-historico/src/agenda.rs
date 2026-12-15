//! Mídia, links e documentos da conversa, busca dentro dela e agendamentos.

use rusqlite::types::Value;
use rusqlite::{Connection, Row, params};

use zap_api::{Agendamento, MensagemUI, ResultadoBusca};

use crate::abertura::Historico;
use crate::erro::ErroHistorico;
use crate::interface::{
    EXPR_NOME_CONVERSA, JUNCOES_CONVERSA, buscar_em, consulta_mensagem, ler_mensagens, limite_sql,
};
use crate::json;

/// Agendamento como está gravado: o do `zap-api` mais o horário previsto de um envio em nova
/// tentativa, que não sai na API.
#[derive(Debug, Clone, Default, PartialEq)]
pub struct AgendamentoGravado {
    pub agendamento: Agendamento,
    /// Horário original do envio que falhou e vai ser tentado de novo (0 = nenhum).
    pub previsto: i64,
}

impl Historico {
    /// Mídia baixável (fotos e vídeos), documentos ou mensagens com link da conversa, das mais
    /// recentes para as mais antigas. Categoria desconhecida devolve a lista vazia.
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::Sqlite`] quando a consulta falha.
    pub fn listar_midias(
        &self,
        conversa: &str,
        categoria: &str,
        limite: usize,
    ) -> Result<Vec<MensagemUI>, ErroHistorico> {
        let filtro = match categoria {
            "midia" => "m.tipo IN ('imagem', 'video') AND m.bruto IS NOT NULL",
            "documentos" => "m.tipo = 'documento'",
            "links" => {
                "m.tipo = 'texto' AND (m.texto LIKE '%http://%' OR m.texto LIKE '%https://%' OR m.texto LIKE '%www.%')"
            }
            _ => return Ok(Vec::new()),
        };
        let lidas = ler_mensagens(
            &self.conexao(),
            &format!(
                "{}
		WHERE m.conversa = ? AND m.apagada = 0 AND {filtro} ORDER BY m.em DESC, m.seq DESC LIMIT ?",
                consulta_mensagem()
            ),
            params![conversa, limite_sql(limite)],
        )?;
        Ok(lidas.into_iter().map(|lida| lida.mensagem).collect())
    }

    /// Conta mídia, documentos e links da conversa ("Mídia, links e docs").
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::Sqlite`] quando a consulta falha.
    pub fn contar_midias(&self, conversa: &str) -> Result<i64, ErroHistorico> {
        Ok(self.conexao().query_row(
            "SELECT count(*) FROM mensagens m WHERE m.conversa = ? AND m.apagada = 0 AND (
		(m.tipo IN ('imagem', 'video') AND m.bruto IS NOT NULL) OR m.tipo = 'documento' OR
		(m.tipo = 'texto' AND (m.texto LIKE '%http://%' OR m.texto LIKE '%https://%' OR m.texto LIKE '%www.%')))",
            [conversa],
            |l| l.get(0),
        )?)
    }

    /// A busca do histórico restrita a uma conversa.
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::Sqlite`] quando a consulta falha.
    pub fn buscar_na_conversa(
        &self,
        conversa: &str,
        q: &str,
        limite: usize,
    ) -> Result<Vec<ResultadoBusca>, ErroHistorico> {
        buscar_em(&self.conexao(), q, conversa, limite)
    }

    /// Cria (ID 0) ou atualiza o agendamento; devolve o ID. Sem conta, vale a `pessoal`; a
    /// atualização zera o horário previsto e o último erro.
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::Sqlite`] quando a gravação falha.
    pub fn salvar_agendamento(&self, a: &Agendamento) -> Result<i64, ErroHistorico> {
        let conta = if a.conta.is_empty() {
            "pessoal"
        } else {
            a.conta.as_str()
        };
        let opcoes = serde_json::to_string(&a.opcoes)?;
        let dias = serde_json::to_string(&a.dias)?;
        let conexao = self.conexao();
        if a.id == 0 {
            conexao.execute(
                "INSERT INTO agendamentos (conta, conversa, tipo, texto, opcoes, multipla, repeticao, dias, hora, data, ativo, proxima)
			VALUES (?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?, ?)",
                params![
                    conta, a.conversa, a.tipo, a.texto, opcoes, a.multipla, a.repeticao, dias, a.hora, a.data, a.ativo,
                    a.proxima
                ],
            )?;
            return Ok(conexao.last_insert_rowid());
        }
        conexao.execute(
            "UPDATE agendamentos SET conta = ?, conversa = ?, tipo = ?, texto = ?, opcoes = ?, multipla = ?,
		repeticao = ?, dias = ?, hora = ?, data = ?, ativo = ?, proxima = ?, previsto = 0, ultimo_erro = '' WHERE id = ?",
            params![
                conta, a.conversa, a.tipo, a.texto, opcoes, a.multipla, a.repeticao, dias, a.hora, a.data, a.ativo,
                a.proxima, a.id
            ],
        )?;
        Ok(a.id)
    }

    /// Agendamentos, os ativos primeiro, pelo próximo envio.
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::Sqlite`] quando a consulta falha.
    pub fn listar_agendamentos(&self) -> Result<Vec<AgendamentoGravado>, ErroHistorico> {
        listar_agendamentos_em(&self.conexao(), " ORDER BY a.ativo DESC, a.proxima", &[])
    }

    /// Os ativos com envio até `agora` (segundos Unix), do mais atrasado para o mais recente.
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::Sqlite`] quando a consulta falha.
    pub fn agendamentos_vencidos(
        &self,
        agora: i64,
    ) -> Result<Vec<AgendamentoGravado>, ErroHistorico> {
        listar_agendamentos_em(
            &self.conexao(),
            " WHERE a.ativo = 1 AND a.proxima > 0 AND a.proxima <= ? ORDER BY a.proxima",
            &[Value::from(agora)],
        )
    }

    /// O agendamento pelo ID.
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::NaoEncontrado`] quando não existe; [`ErroHistorico::Sqlite`] quando a
    /// consulta falha.
    pub fn agendamento_por_id(&self, id: i64) -> Result<AgendamentoGravado, ErroHistorico> {
        Ok(self.conexao().query_row(
            &format!("{} WHERE a.id = ?", consulta_agendamento()),
            [id],
            ler_agendamento,
        )?)
    }

    /// Apaga o agendamento.
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::Sqlite`] quando a gravação falha.
    pub fn apagar_agendamento(&self, id: i64) -> Result<(), ErroHistorico> {
        self.conexao()
            .execute("DELETE FROM agendamentos WHERE id = ?", [id])?;
        Ok(())
    }

    /// Avança para o próximo horário antes de enviar: se o serviço cair no meio do envio, a
    /// mensagem não sai de novo ao subir.
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::Sqlite`] quando a gravação falha.
    pub fn reservar_agendamento(
        &self,
        id: i64,
        proxima: i64,
        ativo: bool,
    ) -> Result<(), ErroHistorico> {
        self.conexao().execute(
            "UPDATE agendamentos SET proxima = ?, ativo = ?, previsto = 0 WHERE id = ?",
            params![proxima, ativo, id],
        )?;
        Ok(())
    }

    /// Grava o envio feito em `em` e o ID da mensagem que saiu.
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::Sqlite`] quando a gravação falha.
    pub fn registrar_sucesso(&self, id: i64, em: i64, mensagem: &str) -> Result<(), ErroHistorico> {
        self.conexao().execute(
            "UPDATE agendamentos SET ultima = ?, ultima_mensagem = ?, ultimo_erro = '' WHERE id = ?",
            params![em, mensagem, id],
        )?;
        Ok(())
    }

    /// Agenda nova tentativa guardando o horário previsto original.
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::Sqlite`] quando a gravação falha.
    pub fn registrar_falha(
        &self,
        id: i64,
        erro: &str,
        proxima: i64,
        previsto: i64,
    ) -> Result<(), ErroHistorico> {
        self.conexao().execute(
            "UPDATE agendamentos SET ultimo_erro = ?, proxima = ?, previsto = ?, ativo = 1 WHERE id = ?",
            params![erro, proxima, previsto, id],
        )?;
        Ok(())
    }

    /// Só anota o erro (ex.: "Enviar agora" que falhou), sem mexer na agenda.
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::Sqlite`] quando a gravação falha.
    pub fn registrar_erro(&self, id: i64, erro: &str) -> Result<(), ErroHistorico> {
        self.conexao().execute(
            "UPDATE agendamentos SET ultimo_erro = ? WHERE id = ?",
            params![erro, id],
        )?;
        Ok(())
    }
}

fn consulta_agendamento() -> String {
    format!(
        "
	SELECT a.id, a.conversa, CASE WHEN a.conta <> 'pessoal' THEN a.conversa ELSE {EXPR_NOME_CONVERSA} END, a.tipo, a.texto, a.opcoes, a.multipla, a.repeticao, a.dias,
		a.hora, a.data, a.ativo, a.proxima, a.ultima, a.ultimo_erro, a.previsto, a.conta, a.ultima_mensagem
	FROM agendamentos a
	LEFT JOIN conversas c ON c.jid = a.conversa{JUNCOES_CONVERSA}"
    )
}

fn listar_agendamentos_em(
    conexao: &Connection,
    onde: &str,
    argumentos: &[Value],
) -> Result<Vec<AgendamentoGravado>, ErroHistorico> {
    let mut comando = conexao.prepare(&format!("{}{onde}", consulta_agendamento()))?;
    let agendamentos = comando
        .query_map(rusqlite::params_from_iter(argumentos), ler_agendamento)?
        .collect::<Result<_, _>>()?;
    Ok(agendamentos)
}

/// Lê um agendamento; opções e dias ilegíveis ficam vazios.
fn ler_agendamento(l: &Row<'_>) -> rusqlite::Result<AgendamentoGravado> {
    let conversa: String = l.get(1)?;
    let nome: Option<String> = l.get(2)?;
    let opcoes: String = l.get(5)?;
    let dias: String = l.get(8)?;
    let conversa_nome = nome
        .filter(|n| !n.is_empty())
        .unwrap_or_else(|| conversa.clone());
    Ok(AgendamentoGravado {
        agendamento: Agendamento {
            id: l.get(0)?,
            conversa,
            conversa_nome,
            tipo: l.get(3)?,
            texto: l.get(4)?,
            opcoes: json::ler(&opcoes).unwrap_or_default(),
            multipla: l.get::<_, i64>(6)? == 1,
            repeticao: l.get(7)?,
            dias: json::ler(&dias).unwrap_or_default(),
            hora: l.get(9)?,
            data: l.get(10)?,
            ativo: l.get::<_, i64>(11)? == 1,
            proxima: l.get(12)?,
            ultima: l.get(13)?,
            ultima_mensagem: l.get(17)?,
            ultimo_erro: l.get(14)?,
            conta: l.get(16)?,
        },
        previsto: l.get(15)?,
    })
}
