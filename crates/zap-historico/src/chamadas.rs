//! Registro de chamada: a linha da ligação na conversa e a transcrição das ligações de agente.

use rusqlite::{OptionalExtension, params};

use zap_api::ItemTranscricao;

use crate::abertura::Historico;
use crate::erro::ErroHistorico;
use crate::gravacao::{Mensagem, salvar_mensagem_em};
use crate::json;

/// O `tipo` da linha da ligação em `mensagens`.
pub const TIPO_CHAMADA: &str = "chamada";

/// Condição SQL sobre a mensagem `n` que conta como não lida quando recebida depois da leitura:
/// toda mensagem, menos a linha de ligação que não foi perdida.
pub(crate) const CONTA_COMO_NAO_LIDA: &str =
    "(n.tipo <> 'chamada' OR NOT EXISTS (SELECT 1 FROM chamadas ch
	WHERE ch.conversa = n.conversa AND ch.id = n.id AND ch.situacao <> 'perdida'))";

/// Como a ligação terminou, para o histórico.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum SituacaoChamada {
    /// Alguém atendeu.
    Atendida,
    /// Tocou e ninguém atendeu (ou caiu antes do atendimento).
    Perdida,
    /// Uma das pontas recusou.
    Recusada,
}

impl SituacaoChamada {
    /// O valor gravado em `chamadas.situacao` e devolvido no `ChamadaUI`.
    pub fn como_texto(self) -> &'static str {
        match self {
            Self::Atendida => "atendida",
            Self::Perdida => "perdida",
            Self::Recusada => "recusada",
        }
    }

    /// O texto da linha na conversa, que também entra na busca.
    fn linha(self, video: bool) -> &'static str {
        match (self, video) {
            (Self::Atendida, false) => "Chamada de voz",
            (Self::Perdida, false) => "Chamada de voz perdida",
            (Self::Atendida, true) => "Chamada de vídeo",
            (Self::Perdida, true) => "Chamada de vídeo perdida",
            (Self::Recusada, _) => "Chamada recusada",
        }
    }
}

/// Uma ligação concluída, como entra no histórico.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct RegistroChamada {
    /// A conversa direta com a outra ponta.
    pub conversa: String,
    /// ID da chamada.
    pub id: String,
    /// Esta conta ligou.
    pub de_mim: bool,
    /// Quando começou a tocar, em segundos Unix.
    pub em: i64,
    pub situacao: SituacaoChamada,
    /// Segundos de conversa desde o atendimento.
    pub duracao: i64,
    /// Ligação de vídeo.
    pub video: bool,
}

impl Historico {
    /// Grava a ligação que acabou: a linha na conversa (`tipo` "chamada") e a situação. Só o
    /// primeiro registro de cada chamada vale (o fim repetido devolve `false` e não muda nada).
    /// Só a perdida de outra pessoa conta como não lida; a linha nunca vira recibo nem chave de
    /// mensagem do WhatsApp.
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::Sqlite`] quando a transação falha.
    pub fn gravar_chamada(&self, registro: &RegistroChamada) -> Result<bool, ErroHistorico> {
        let linha = Mensagem {
            conversa: registro.conversa.clone(),
            id: registro.id.clone(),
            remetente: if registro.de_mim {
                String::new()
            } else {
                registro.conversa.clone()
            },
            de_mim: registro.de_mim,
            em: registro.em,
            tipo: TIPO_CHAMADA.to_owned(),
            texto: registro.situacao.linha(registro.video).to_owned(),
            ..Mensagem::default()
        };
        let conexao = self.conexao();
        let transacao = conexao.unchecked_transaction()?;
        let inserida = salvar_mensagem_em(&transacao, &linha, None)?;
        if inserida {
            transacao.execute(
                "INSERT INTO chamadas (conversa, id, situacao, duracao, video) VALUES (?, ?, ?, ?, ?)",
                params![
                    registro.conversa,
                    registro.id,
                    registro.situacao.como_texto(),
                    registro.duracao,
                    registro.video
                ],
            )?;
        }
        transacao.commit()?;
        Ok(inserida)
    }

    /// O horário da linha de chamada mais recente de outra pessoa ainda não lida na conversa, ou
    /// zero: abrir a conversa avança a leitura até ela, sem recibo (ela não existe no WhatsApp).
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::Sqlite`] quando a consulta falha.
    pub fn chamada_nao_lida_ate(&self, conversa: &str) -> Result<i64, ErroHistorico> {
        Ok(self.conexao().query_row(
            "SELECT COALESCE(MAX(m.em), 0) FROM mensagens m JOIN conversas c ON c.jid = m.conversa
		WHERE m.conversa = ? AND m.tipo = ? AND m.de_mim = 0 AND m.em > c.lida_ate",
            params![conversa, TIPO_CHAMADA],
            |l| l.get(0),
        )?)
    }

    /// Troca a transcrição da chamada `id` por `itens` (a ponte manda a transcrição inteira); a
    /// lista vazia tira a transcrição. Devolve a conversa da chamada.
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::NaoEncontrado`] quando a chamada não está no histórico e
    /// [`ErroHistorico::Sqlite`] quando a gravação falha.
    pub fn gravar_transcricao(
        &self,
        id: &str,
        itens: &[ItemTranscricao],
    ) -> Result<String, ErroHistorico> {
        // Sem fala nenhuma, a chamada fica sem transcrição.
        let texto = if itens.is_empty() {
            None
        } else {
            Some(serde_json::to_string(itens)?)
        };
        self.conexao()
            .query_row(
                "UPDATE chamadas SET transcricao = ? WHERE id = ? RETURNING conversa",
                params![texto, id],
                |l| l.get(0),
            )
            .optional()?
            .ok_or(ErroHistorico::NaoEncontrado)
    }

    /// A transcrição da chamada `id`, na ordem das falas; vazia quando não há.
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::NaoEncontrado`] quando a chamada não está no histórico,
    /// [`ErroHistorico::Json`] quando a transcrição gravada não decodifica e
    /// [`ErroHistorico::Sqlite`] quando a consulta falha.
    pub fn transcricao(&self, id: &str) -> Result<Vec<ItemTranscricao>, ErroHistorico> {
        let gravada: Option<String> = self
            .conexao()
            .query_row("SELECT transcricao FROM chamadas WHERE id = ?", [id], |l| {
                l.get(0)
            })
            .optional()?
            .ok_or(ErroHistorico::NaoEncontrado)?;
        match gravada {
            Some(texto) => Ok(json::ler(&texto)?),
            None => Ok(Vec::new()),
        }
    }
}
