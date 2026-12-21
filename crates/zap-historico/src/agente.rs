//! Fila persistente da ponte de agente: pedidos de quem a [`Politica`] da conta autoriza (na
//! conversa direta ou por menção num grupo autorizado), posse do pedido pelo gateway, respostas
//! idempotentes e o estado para a tela.
//!
//! A política vem de quem chama (o `conta.toml` da conta) e é conferida de novo em cada leitura:
//! tirar alguém dos autorizados invalida na hora os pedidos dele que ainda não foram assumidos.

use jiff::Timestamp;
use rusqlite::{Connection, OptionalExtension, named_params, params};
use serde::{Deserialize, Serialize};

use zap_api::{EntradaAgente, EstadoAgente, MensagemUI, OcorrenciaAgente};
use zap_regras::agente::{self, Politica};

use crate::abertura::Historico;
use crate::erro::ErroHistorico;
use crate::estado::meta_em;
use crate::gravacao::Mensagem;
use crate::interface::mensagem_por_id_em;

/// Chave em `meta` do nome que o agente informou ao iniciar.
pub const META_AGENTE_NOME: &str = "agente_nome";

/// Chave em `meta` da última marca de saúde do agente (segundos Unix em texto).
pub const META_AGENTE_VISTO: &str = "agente_visto";

/// Chave em `meta` do último erro que o agente informou.
pub const META_AGENTE_ERRO: &str = "agente_erro";

/// Idade máxima, em segundos, de um pedido de grupo em relação a `agora`: a mesma da menção
/// que o autoriza.
const IDADE_GRUPO: i64 = agente::IDADE_MAXIMA.as_secs();

/// Tolerância, em segundos, de um pedido de grupo com horário à frente de `agora`.
const FOLGA_FUTURA: i64 = agente::FOLGA_FUTURA.as_secs();

/// A entrada `e` sobre a mensagem `m` continua valendo pela política (`:autorizados` e
/// `:grupos` em JSON): quem pediu é autorizado e pediu na conversa direta dele ou, com mensagem
/// de outra pessoa, num grupo autorizado.
const VALIDA: &str = "m.apagada=0
 AND EXISTS(SELECT 1 FROM json_each(:autorizados) WHERE value=e.solicitante)
 AND (m.conversa=e.solicitante
  OR (m.de_mim=0 AND EXISTS(SELECT 1 FROM json_each(:grupos) WHERE value=m.conversa)))";

/// Resultado gravado de uma resposta do agente (a chave é a identidade da resposta).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct RespostaAgente {
    pub estado: String,
    pub id: String,
    pub em: i64,
    pub erro: String,
}

/// Resultado da reserva de uma resposta: o que já estava gravado e se a reserva é nova.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ReservaResposta {
    pub resposta: RespostaAgente,
    /// `true` quando esta chamada criou a reserva; `false` quando ela já existia.
    pub nova: bool,
}

/// As listas da política em JSON, para o `json_each` de [`VALIDA`].
fn listas(politica: &Politica) -> Result<(String, String), ErroHistorico> {
    Ok((
        serde_json::to_string(politica.autorizados())?,
        serde_json::to_string(politica.grupos())?,
    ))
}

impl Historico {
    /// Pedidos pendentes com `seq` maior que `depois`, na ordem de chegada (no máximo 100): os
    /// da conversa direta e os de grupo feitos até cinco minutos antes de `agora`, todos ainda
    /// autorizados por `politica`, com quem pediu (no grupo, por menção direta).
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::Sqlite`] quando a consulta falha.
    pub fn pendentes_agente(
        &self,
        politica: &Politica,
        depois: i64,
        agora: Timestamp,
    ) -> Result<Vec<EntradaAgente>, ErroHistorico> {
        let conexao = self.conexao();
        let (autorizados, grupos) = listas(politica)?;
        let mut comando = conexao.prepare(&format!(
            "SELECT m.conversa,m.id,e.solicitante FROM agente_entradas e JOIN mensagens m ON m.seq=e.seq
 WHERE e.estado='pendente' AND e.seq>:depois AND {VALIDA}
 AND (m.conversa=e.solicitante OR m.em>=:desde) ORDER BY e.seq LIMIT 100"
        ))?;
        let chaves: Vec<(String, String, String)> = comando
            .query_map(
                named_params! {
                    ":depois": depois,
                    ":autorizados": autorizados,
                    ":grupos": grupos,
                    ":desde": agora.as_second() - IDADE_GRUPO,
                },
                |l| Ok((l.get(0)?, l.get(1)?, l.get(2)?)),
            )?
            .collect::<Result<_, _>>()?;
        chaves
            .into_iter()
            .map(|(conversa, id, solicitante)| {
                Ok(EntradaAgente {
                    aprovacao: None,
                    mencao_direta: conversa != solicitante,
                    mensagem: mensagem_por_id_em(&conexao, &conversa, &id)?,
                    solicitante,
                })
            })
            .collect()
    }

    /// Assume o pedido `seq` para `gateway`: só um consumidor consegue, e só se o pedido ainda
    /// está pendente, não foi apagado e continua autorizado por `politica`.
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::Conflito`] quando o gateway é vazio ou o pedido não pode ser assumido;
    /// [`ErroHistorico::Sqlite`] quando a gravação falha.
    pub fn assumir_agente(
        &self,
        politica: &Politica,
        seq: i64,
        gateway: &str,
    ) -> Result<(), ErroHistorico> {
        if gateway.is_empty() {
            return Err(ErroHistorico::Conflito);
        }
        let (autorizados, grupos) = listas(politica)?;
        let alteradas = self.conexao().execute(
            &format!(
                "UPDATE agente_entradas AS e SET estado='executando',gateway=:gateway
 WHERE e.seq=:seq AND e.estado='pendente'
 AND EXISTS(SELECT 1 FROM mensagens m WHERE m.seq=e.seq AND {VALIDA})"
            ),
            named_params! {
                ":gateway": gateway,
                ":seq": seq,
                ":autorizados": autorizados,
                ":grupos": grupos,
            },
        )?;
        if alteradas != 1 {
            return Err(ErroHistorico::Conflito);
        }
        Ok(())
    }

    /// Conclui o pedido de `gateway` como `concluida`, `falha` ou `incerto`, com o motivo.
    /// Repetir a mesma conclusão não é erro.
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::EstadoAgenteInvalido`] quando o estado é outro;
    /// [`ErroHistorico::Conflito`] quando o pedido não está com esse gateway;
    /// [`ErroHistorico::Sqlite`] quando a gravação falha.
    pub fn concluir_agente(
        &self,
        seq: i64,
        gateway: &str,
        estado: &str,
        motivo: &str,
    ) -> Result<(), ErroHistorico> {
        if !matches!(estado, "concluida" | "falha" | "incerto") {
            return Err(ErroHistorico::EstadoAgenteInvalido);
        }
        let alteradas = self.conexao().execute(
            "UPDATE agente_entradas SET estado=?,erro=? WHERE seq=? AND gateway=? AND estado IN ('executando',?)",
            params![estado, motivo, seq, gateway, estado],
        )?;
        if alteradas != 1 {
            return Err(ErroHistorico::Conflito);
        }
        Ok(())
    }

    /// Marca como incertos os pedidos em execução de outros gateways (o agente reiniciou no
    /// meio). Só o agente chama, depois de adquirir o lock exclusivo do socket.
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::Conflito`] quando o gateway é vazio; [`ErroHistorico::Sqlite`] quando a
    /// gravação falha.
    pub fn iniciar_agente(&self, gateway: &str) -> Result<(), ErroHistorico> {
        if gateway.is_empty() {
            return Err(ErroHistorico::Conflito);
        }
        self.conexao().execute(
            "UPDATE agente_entradas SET estado='incerto',erro='O agente reiniciou durante o processamento; confira o resultado antes de repetir.' WHERE estado='executando' AND gateway<>?",
            [gateway],
        )?;
        Ok(())
    }

    /// A mensagem do pedido `seq` em execução por `gateway`, se ainda está autorizada.
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::Conflito`] quando o pedido não está em execução por esse gateway, foi
    /// apagado ou deixou de ser autorizado; [`ErroHistorico::Sqlite`] quando a leitura falha.
    pub fn mensagem_agente(
        &self,
        politica: &Politica,
        seq: i64,
        gateway: &str,
    ) -> Result<MensagemUI, ErroHistorico> {
        let conexao = self.conexao();
        let (autorizados, grupos) = listas(politica)?;
        let chave: Option<(String, String)> = conexao
            .query_row(
                &format!(
                    "SELECT m.conversa,m.id FROM agente_entradas e JOIN mensagens m ON m.seq=e.seq
 WHERE e.seq=:seq AND e.gateway=:gateway AND e.estado='executando' AND {VALIDA}"
                ),
                named_params! {
                    ":seq": seq,
                    ":gateway": gateway,
                    ":autorizados": autorizados,
                    ":grupos": grupos,
                },
                |l| Ok((l.get(0)?, l.get(1)?)),
            )
            .optional()?;
        let (conversa, id) = chave.ok_or(ErroHistorico::Conflito)?;
        mensagem_por_id_em(&conexao, &conversa, &id)
    }

    /// Põe na fila o pedido `m` feito por menção num grupo. `solicitante` vem do evento
    /// autenticado do WhatsApp (nunca do texto, da citação ou do nome do contato), e a menção já
    /// foi conferida por [`agente::autoriza_mencao`]. Fora de grupo autorizado, de quem não é
    /// autorizado, minha ou fora da janela de `agora` (cinco minutos antes, um depois), não faz
    /// nada.
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::Sqlite`] quando a gravação falha.
    pub fn enfileirar_mencao(
        &self,
        politica: &Politica,
        m: &Mensagem,
        solicitante: &str,
        agora: Timestamp,
    ) -> Result<(), ErroHistorico> {
        let agora = agora.as_second();
        if !politica.autoriza_grupo(&m.conversa)
            || m.de_mim
            || !politica.autoriza_conversa(solicitante)
            || m.em < agora - IDADE_GRUPO
            || m.em > agora + FOLGA_FUTURA
        {
            return Ok(());
        }
        self.conexao().execute(
            "INSERT INTO agente_entradas(seq,solicitante) SELECT seq,? FROM mensagens
 WHERE conversa=? AND id=? AND de_mim=0 AND apagada=0 ON CONFLICT(seq) DO NOTHING",
            params![solicitante, m.conversa, m.id],
        )?;
        Ok(())
    }

    /// Se `gateway`, que assumiu o pedido `seq` feito no grupo `destino`, pode responder nele:
    /// só no próprio grupo do pedido, ainda autorizado por `politica`. Qualquer falha de leitura
    /// nega.
    pub fn autoriza_resposta_grupo(
        &self,
        politica: &Politica,
        seq: i64,
        gateway: &str,
        destino: &str,
    ) -> bool {
        if gateway.is_empty() || !politica.autoriza_grupo(destino) {
            return false;
        }
        let Ok((autorizados, grupos)) = listas(politica) else {
            return false;
        };
        self.conexao()
            .query_row(
                &format!(
                    "SELECT EXISTS(SELECT 1 FROM agente_entradas e JOIN mensagens m ON m.seq=e.seq
 WHERE e.seq=:seq AND e.gateway=:gateway AND e.estado='executando' AND m.conversa=:destino
 AND {VALIDA})"
                ),
                named_params! {
                    ":seq": seq,
                    ":gateway": gateway,
                    ":destino": destino,
                    ":autorizados": autorizados,
                    ":grupos": grupos,
                },
                |l| l.get::<_, bool>(0),
            )
            .unwrap_or(false)
    }

    /// Reserva a resposta de identidade `chave` como incerta antes do envio, criada em `agora`.
    /// Devolve o que já estava gravado e se a reserva é nova: uma resposta já reservada não é
    /// enviada de novo.
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::RespostaReutilizada`] quando a chave já existe com outro resumo;
    /// [`ErroHistorico::Sqlite`] quando a gravação ou a leitura falha.
    pub fn reservar_resposta_agente(
        &self,
        chave: &str,
        resumo: &str,
        destino: &str,
        descricao: &str,
        agora: Timestamp,
    ) -> Result<ReservaResposta, ErroHistorico> {
        let conexao = self.conexao();
        let inseridas = conexao.execute(
            "INSERT INTO agente_respostas(chave,resumo,estado,destino,descricao,criada_em) VALUES (?,?,'incerto',?,?,?) ON CONFLICT(chave) DO NOTHING",
            params![chave, resumo, destino, descricao, agora.as_second()],
        )?;
        let (anterior, resposta) = conexao.query_row(
            "SELECT resumo,estado,id,em,erro FROM agente_respostas WHERE chave=?",
            [chave],
            |l| {
                Ok((
                    l.get::<_, String>(0)?,
                    RespostaAgente {
                        estado: l.get(1)?,
                        id: l.get(2)?,
                        em: l.get(3)?,
                        erro: l.get(4)?,
                    },
                ))
            },
        )?;
        if anterior != resumo {
            return Err(ErroHistorico::RespostaReutilizada);
        }
        Ok(ReservaResposta {
            resposta,
            nova: inseridas == 1,
        })
    }

    /// Grava o resultado da resposta reservada.
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::Sqlite`] quando a gravação falha.
    pub fn registrar_resposta_agente(
        &self,
        chave: &str,
        resposta: &RespostaAgente,
    ) -> Result<(), ErroHistorico> {
        self.conexao().execute(
            "UPDATE agente_respostas SET estado=?,id=?,em=?,erro=? WHERE chave=?",
            params![
                resposta.estado,
                resposta.id,
                resposta.em,
                resposta.erro,
                chave
            ],
        )?;
        Ok(())
    }

    /// Solta a chave reservada de um envio que com certeza não saiu: o próximo pedido com ela
    /// envia. A chave com o envio confirmado fica.
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::Sqlite`] quando a gravação falha.
    pub fn liberar_resposta_agente(&self, chave: &str) -> Result<(), ErroHistorico> {
        self.conexao().execute(
            "DELETE FROM agente_respostas WHERE chave=? AND estado='incerto'",
            [chave],
        )?;
        Ok(())
    }

    /// Contagens da fila por estado, respostas incertas, as últimas ocorrências (falhas e
    /// incertezas) e as marcas de saúde gravadas em `meta`.
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::Sqlite`] quando uma consulta falha.
    pub fn estado_agente(&self) -> Result<EstadoAgente, ErroHistorico> {
        let conexao = self.conexao();
        let mut comando =
            conexao.prepare("SELECT estado,count(*) FROM agente_entradas GROUP BY estado")?;
        let contagens = comando
            .query_map([], |l| Ok((l.get(0)?, l.get(1)?)))?
            .collect::<Result<_, _>>()?;
        Ok(EstadoAgente {
            respostas_incertas: conexao.query_row(
                "SELECT count(*) FROM agente_respostas WHERE estado='incerto'",
                [],
                |l| l.get(0),
            )?,
            ocorrencias: ocorrencias(&conexao)?,
            agente_visto: meta_em(&conexao, META_AGENTE_VISTO)?,
            agente_erro: meta_em(&conexao, META_AGENTE_ERRO)?,
            agente_nome: meta_em(&conexao, META_AGENTE_NOME)?,
            automacao_erro: meta_em(&conexao, "automacao_erro")?,
            contagens,
        })
    }
}

/// A conversa direta autorizada por `politica` põe na fila, na transação de quem grava, a
/// mensagem `m` de outra pessoa que acabou de ser inserida.
pub(crate) fn enfileirar_conversa_em(
    conexao: &Connection,
    politica: &Politica,
    m: &Mensagem,
) -> Result<(), ErroHistorico> {
    if m.de_mim || !politica.autoriza_conversa(&m.conversa) {
        return Ok(());
    }
    conexao.execute(
        "INSERT INTO agente_entradas(seq,solicitante) SELECT seq,conversa FROM mensagens
 WHERE conversa=? AND id=? ON CONFLICT(seq) DO NOTHING",
        params![m.conversa, m.id],
    )?;
    Ok(())
}

fn ocorrencias(conexao: &Connection) -> Result<Vec<OcorrenciaAgente>, ErroHistorico> {
    let mut comando = conexao.prepare(
        "SELECT 'Pedido',CAST(e.seq AS TEXT),m.conversa,COALESCE(substr(m.texto,1,500),''),e.erro,m.em,e.estado FROM agente_entradas e JOIN mensagens m ON m.seq=e.seq WHERE e.estado IN ('falha','incerto')
 UNION ALL SELECT 'Resposta',chave,destino,descricao,CASE WHEN erro='' THEN 'A tentativa não teve confirmação local; confira antes de repetir.' ELSE erro END,criada_em,estado FROM agente_respostas WHERE estado IN ('incerto','falha') ORDER BY 6 DESC LIMIT 30",
    )?;
    let ocorrencias = comando
        .query_map([], |l| {
            Ok(OcorrenciaAgente {
                origem: l.get(0)?,
                identidade: l.get(1)?,
                destino: l.get(2)?,
                descricao: l.get(3)?,
                erro: l.get(4)?,
                em: l.get(5)?,
                estado: l.get(6)?,
            })
        })?
        .collect::<Result<_, _>>()?;
    Ok(ocorrencias)
}
