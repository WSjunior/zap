//! Menus interativos recebidos numa conversa direta, com escolha única e imutável.

use jiff::Timestamp;
use rusqlite::{Connection, OptionalExtension, params};

use zap_api::Interacao;

use crate::abertura::Historico;
use crate::erro::ErroHistorico;
use crate::estado::inserir_meta_se_ausente_em;
use crate::json;

/// Idade máxima, em segundos, de um menu que ainda aceita escolha.
const IDADE_MAXIMA: i64 = 5 * 60;

/// Tolerância, em segundos, de um menu com horário à frente de `agora`.
const TOLERANCIA_FUTURO: i64 = 60;

impl Historico {
    /// Guarda o menu da mensagem `id` da conversa; um menu já guardado fica como está.
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::Json`] quando o menu não serializa; [`ErroHistorico::Sqlite`] quando a
    /// gravação falha.
    pub fn guardar_interacao(
        &self,
        conversa: &str,
        id: &str,
        interacao: &Interacao,
    ) -> Result<(), ErroHistorico> {
        inserir_meta_se_ausente_em(
            &self.conexao(),
            &chave_interacao(conversa, id),
            &serde_json::to_string(interacao)?,
        )
    }

    /// O menu da mensagem `id`, lido sempre do registro original (nunca autorizado por um
    /// rótulo exibido): só de quem conversa com a conta, recebida, nem apagada nem editada.
    /// Fora da janela de `agora` (cinco minutos antes, um depois), vem fechado.
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::NaoEncontrado`] quando o menu não existe nessas condições; [`ErroHistorico::Json`] quando o gravado é inválido;
    /// [`ErroHistorico::Sqlite`] quando a leitura falha.
    pub fn ler_interacao(
        &self,
        conversa: &str,
        id: &str,
        agora: Timestamp,
    ) -> Result<Interacao, ErroHistorico> {
        ler_interacao_em(&self.conexao(), conversa, id, agora).map(|(interacao, _)| interacao)
    }

    /// Toma a escolha `opcao` no menu da mensagem `id`, fechando-o e guardando a opção antes de
    /// qualquer envio pela rede: a troca compara o registro inteiro gravado, e não há nova tentativa depois de uma
    /// confirmação incerta, nem depois de reiniciar o processo.
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::Conflito`] quando o menu está fechado, a opção não é dele ou
    /// outro pedido o tomou antes; os de [`Historico::ler_interacao`] quando a leitura falha.
    pub fn tomar_interacao(
        &self,
        conversa: &str,
        id: &str,
        opcao: &str,
        agora: Timestamp,
    ) -> Result<Interacao, ErroHistorico> {
        let conexao = self.conexao();
        let (mut interacao, gravado) = ler_interacao_em(&conexao, conversa, id, agora)?;
        if interacao.fechada || !interacao.opcoes.iter().any(|o| o.id == opcao) {
            return Err(ErroHistorico::Conflito);
        }
        interacao.fechada = true;
        // A opção vai no mesmo registro, para o cliente mostrar o que foi escolhido.
        interacao.escolhida = Some(opcao.to_owned());
        // Compara com o texto gravado, não com uma nova serialização: o JSON de bancos de versões
        // anteriores escapa HTML e grava `null` nas listas vazias.
        let alteradas = conexao.execute(
            "UPDATE meta SET valor=? WHERE chave=? AND valor=?",
            params![
                serde_json::to_string(&interacao)?,
                chave_interacao(conversa, id),
                gravado
            ],
        )?;
        if alteradas != 1 {
            return Err(ErroHistorico::Conflito);
        }
        Ok(interacao)
    }
}

fn chave_interacao(conversa: &str, id: &str) -> String {
    format!("ui_interacao:{conversa}:{id}")
}

/// O menu e o texto gravado dele.
fn ler_interacao_em(
    conexao: &Connection,
    conversa: &str,
    id: &str,
    agora: Timestamp,
) -> Result<(Interacao, String), ErroHistorico> {
    let gravado: String = conexao
        .query_row(
            "SELECT meta.valor FROM meta JOIN mensagens m ON m.conversa=? AND m.id=? WHERE meta.chave=? AND m.tipo='interativo' AND m.de_mim=0 AND m.apagada=0 AND m.editada=0 AND (m.remetente=? OR m.remetente LIKE '%@lid')",
            params![conversa, id, chave_interacao(conversa, id), conversa],
            |l| l.get(0),
        )
        .optional()?
        .ok_or(ErroHistorico::NaoEncontrado)?;
    let mut interacao: Interacao = json::ler(&gravado)?;
    let agora = agora.as_second();
    if interacao.em < agora - IDADE_MAXIMA || interacao.em > agora + TOLERANCIA_FUTURO {
        interacao.fechada = true;
    }
    Ok((interacao, gravado))
}
