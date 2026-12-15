//! Menus de aprovação do agente na conversa com o dono da conta.

use jiff::Timestamp;
use rusqlite::{OptionalExtension, params};
use serde::{Deserialize, Serialize};

use zap_api::{ConfirmacaoMenu, EscolhaAprovacao};
use zap_regras::agente::Politica;

use crate::abertura::Historico;
use crate::erro::ErroHistorico;
use crate::estado::{inserir_meta_se_ausente_em, meta_em};
use crate::json;

/// Validade, em segundos, de um menu de aprovação.
const VALIDADE_MENU: i64 = 24 * 60 * 60;

/// Descrição com que a resposta de um menu de aprovação é reservada.
const DESCRICAO_APROVACAO: &str = "aprovacao:  [Aprovação]";

/// Controle durável de um menu enviado: para quem, os IDs das opções e se já foi usado.
#[derive(Debug, Default, Serialize, Deserialize)]
#[serde(default)]
struct ControleMenu {
    para: String,
    ids: Vec<String>,
    usado: bool,
    em: i64,
}

/// A chave em `meta` do controle do menu `id`.
fn chave_menu(id: &str) -> String {
    format!("agente_menu:{id}")
}

impl Historico {
    /// Se a mensagem `id` é um menu de aprovação que esta conta registrou.
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::Sqlite`] quando a leitura falha.
    pub fn menu_registrado(&self, id: &str) -> Result<bool, ErroHistorico> {
        Ok(!meta_em(&self.conexao(), &chave_menu(id))?.is_empty())
    }

    /// Registra o menu `id` enviado ao dono de `politica` em `agora`, com os IDs das opções. Só
    /// o envio local confirmado registra; texto recebido não cria controle. Um menu já
    /// registrado fica como está.
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::Conflito`] quando o ID é vazio ou o destino não é o dono;
    /// [`ErroHistorico::Sqlite`] quando a gravação falha.
    pub fn registrar_menu_aprovacao(
        &self,
        politica: &Politica,
        id: &str,
        para: &str,
        ids: &[String],
        agora: Timestamp,
    ) -> Result<(), ErroHistorico> {
        let conexao = self.conexao();
        if id.is_empty() || !politica.e_dono(para) {
            return Err(ErroHistorico::Conflito);
        }
        let controle = ControleMenu {
            para: para.to_owned(),
            ids: ids.to_vec(),
            usado: false,
            em: agora.as_second(),
        };
        inserir_meta_se_ausente_em(
            &conexao,
            &chave_menu(id),
            &serde_json::to_string(&controle)?,
        )
    }

    /// Consome a escolha `escolha` feita pelo dono de `politica` na mensagem `id`: só vale na
    /// conversa com o dono, para um menu registrado, não usado, com menos de 24 horas em
    /// `agora` e com a opção entre as do menu. Consome antes de publicar a mensagem; uma queda
    /// nesse intervalo falha fechada. Devolve se consumiu.
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::Json`] ou [`ErroHistorico::Sqlite`] quando a leitura ou a transação
    /// falha.
    pub fn consumir_escolha_aprovacao(
        &self,
        politica: &Politica,
        conversa: &str,
        remetente: &str,
        id: &str,
        escolha: &EscolhaAprovacao,
        agora: Timestamp,
    ) -> Result<bool, ErroHistorico> {
        let conexao = self.conexao();
        if !politica.e_dono(conversa) || remetente != conversa || id.is_empty() {
            return Ok(false);
        }
        let transacao = conexao.unchecked_transaction()?;
        let chave_menu = chave_menu(&escolha.resposta_a);
        let texto: Option<String> = transacao
            .query_row("SELECT valor FROM meta WHERE chave=?", [&chave_menu], |l| {
                l.get(0)
            })
            .optional()?;
        let Some(texto) = texto else {
            return Ok(false);
        };
        let mut controle: ControleMenu = json::ler(&texto)?;
        if controle.usado
            || controle.para != conversa
            || controle.em < agora.as_second() - VALIDADE_MENU
            || !controle.ids.contains(&escolha.id)
        {
            return Ok(false);
        }
        controle.usado = true;
        transacao.execute(
            "UPDATE meta SET valor=? WHERE chave=?",
            params![serde_json::to_string(&controle)?, chave_menu],
        )?;
        inserir_meta_se_ausente_em(
            &transacao,
            &format!("agente_escolha:{id}"),
            &serde_json::to_string(escolha)?,
        )?;
        transacao.commit()?;
        Ok(true)
    }

    /// Confere a reserva exata de uma aprovação para a conversa com o dono de `politica`: devolve só a
    /// identidade de entrega, nunca corpo nem opções. Sem envio confirmado, o ID vem vazio; com
    /// ele, `opcao` precisa ser do controle durável da mesma mensagem (que pode já estar usado:
    /// o clique é consumido antes de ser publicado ao agente).
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::NaoEncontrado`] quando não há reserva, o controle não bate ou a opção
    /// não é do menu; [`ErroHistorico::Sqlite`] quando a leitura falha.
    pub fn confirmar_menu_aprovacao(
        &self,
        politica: &Politica,
        chave: &str,
        opcao: &str,
    ) -> Result<ConfirmacaoMenu, ErroHistorico> {
        let conexao = self.conexao();
        let mut confirmacao = conexao.query_row(
            "SELECT estado,id,destino FROM agente_respostas WHERE chave=? AND destino=? AND descricao=?",
            params![chave, politica.dono(), DESCRICAO_APROVACAO],
            |l| {
                Ok(ConfirmacaoMenu {
                    estado: l.get(0)?,
                    id: l.get(1)?,
                    para: l.get(2)?,
                })
            },
        )?;
        if confirmacao.estado != "enviada" {
            confirmacao.id = String::new();
            return Ok(confirmacao);
        }
        let texto = meta_em(&conexao, &chave_menu(&confirmacao.id))?;
        match json::ler::<ControleMenu>(&texto) {
            Ok(controle)
                if controle.para == confirmacao.para
                    && !confirmacao.id.is_empty()
                    && controle.ids.iter().any(|id| id == opcao) =>
            {
                Ok(confirmacao)
            }
            _ => Err(ErroHistorico::NaoEncontrado),
        }
    }

    /// A escolha consumida na mensagem `id` (`None` quando não houve).
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::Json`] quando a gravada é inválida; [`ErroHistorico::Sqlite`] quando a
    /// leitura falha.
    pub fn escolha_aprovacao(&self, id: &str) -> Result<Option<EscolhaAprovacao>, ErroHistorico> {
        let texto = meta_em(&self.conexao(), &format!("agente_escolha:{id}"))?;
        if texto.is_empty() {
            return Ok(None);
        }
        Ok(Some(json::ler(&texto)?))
    }
}
