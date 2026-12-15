//! Registro estatístico das tentativas de envio dos agentes, sem o conteúdo.

use jiff::ZonedDateTime;
use rusqlite::{Connection, params};

use zap_api::{ContagemEnvios, ResumoEnvios};

use crate::abertura::Historico;
use crate::erro::ErroHistorico;

impl Historico {
    /// Contagens de envios no total e no dia de `agora` (do início do dia ao início do seguinte,
    /// no fuso de `agora`), com o último envio, a última falha e o erro dela.
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::Tempo`] quando o início do dia não é representável no fuso;
    /// [`ErroHistorico::Sqlite`] quando a consulta falha.
    pub fn estatisticas_envios(
        &self,
        agora: &ZonedDateTime,
    ) -> Result<ResumoEnvios, ErroHistorico> {
        let inicio = agora.start_of_day()?.timestamp().as_second();
        let fim = agora.tomorrow()?.start_of_day()?.timestamp().as_second();
        let conexao = self.conexao();
        let mut resumo = ResumoEnvios {
            total: contar(&conexao, 0, 1 << 62)?,
            hoje: contar(&conexao, inicio, fim)?,
            ..ResumoEnvios::default()
        };
        resumo.ultimo_envio = conexao.query_row(
            "SELECT COALESCE(max(em),0) FROM envios WHERE id_mensagem <> ''",
            [],
            |l| l.get(0),
        )?;
        resumo.ultima_falha = conexao.query_row(
            "SELECT COALESCE(max(em),0) FROM envios WHERE erro <> ''",
            [],
            |l| l.get(0),
        )?;
        if resumo.ultima_falha > 0 {
            resumo.ultimo_erro = conexao.query_row(
                "SELECT erro FROM envios WHERE erro <> '' ORDER BY em DESC, id DESC LIMIT 1",
                [],
                |l| l.get(0),
            )?;
        }
        Ok(resumo)
    }

    /// Guarda só o resultado da tentativa (origem, agente, tipo, ID da mensagem enviada ou o
    /// erro), sem o conteúdo da mensagem.
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::OrigemEnvioInvalida`] quando a origem não é `aviso`, `agendamento` nem
    /// `manual`; [`ErroHistorico::TipoEnvioInvalido`] quando o tipo não é de mensagem enviável;
    /// [`ErroHistorico::Sqlite`] quando a gravação falha.
    pub fn registrar_envio(
        &self,
        origem: &str,
        agente: &str,
        tipo: &str,
        id: &str,
        erro: &str,
        em: i64,
    ) -> Result<(), ErroHistorico> {
        if !matches!(origem, "aviso" | "agendamento" | "manual") {
            return Err(ErroHistorico::OrigemEnvioInvalida);
        }
        if !matches!(
            tipo,
            "texto" | "enquete" | "imagem" | "video" | "audio" | "documento"
        ) {
            return Err(ErroHistorico::TipoEnvioInvalido);
        }
        self.conexao().execute(
            "INSERT INTO envios (em,origem,agente,tipo,id_mensagem,erro) VALUES (?,?,?,?,?,?)",
            params![em, origem, agente, tipo, id, erro],
        )?;
        Ok(())
    }
}

fn contar(conexao: &Connection, desde: i64, ate: i64) -> Result<ContagemEnvios, ErroHistorico> {
    Ok(conexao.query_row(
        "SELECT
		COALESCE(sum(id_mensagem <> ''),0),
		COALESCE(sum(id_mensagem <> '' AND origem='aviso'),0),
		COALESCE(sum(id_mensagem <> '' AND origem='agendamento'),0),
		COALESCE(sum(id_mensagem <> '' AND origem='manual'),0),
		COALESCE(sum(erro <> ''),0) FROM envios WHERE em >= ? AND em < ?",
        params![desde, ate],
        |l| {
            Ok(ContagemEnvios {
                enviados: l.get(0)?,
                avisos: l.get(1)?,
                agendamentos: l.get(2)?,
                manuais: l.get(3)?,
                falhas: l.get(4)?,
            })
        },
    )?)
}
