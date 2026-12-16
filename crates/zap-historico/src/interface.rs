//! Consultas da interface: lista de conversas, mensagens com citação, reações, votos e menções,
//! busca e nomes.

use std::collections::HashMap;

use rusqlite::{Connection, OptionalExtension, Row, params, params_from_iter};
use unicode_properties::{GeneralCategory, GeneralCategoryGroup, UnicodeGeneralCategory};

use zap_api::{
    ChamadaUI, Citacao, Contato, MensagemUI, Reacao, ResultadoBusca, ResumoConversa, Voto,
};
use zap_regras::{destino, midia};

use crate::abertura::Historico;
use crate::chamadas::{CONTA_COMO_NAO_LIDA, TIPO_CHAMADA};
use crate::citacao::{citacao_do_payload, limitar_citacao};
use crate::erro::ErroHistorico;
use crate::gravacao::candidatos_em;

/// Mensagem identificada para recibos e app state.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct ChaveMensagem {
    pub id: String,
    pub remetente: String,
    pub de_mim: bool,
    pub em: i64,
}

/// Nome da conversa pelas regras da `v_mensagens`: a agenda do telefone vence o push name.
pub(crate) const EXPR_NOME_CONVERSA: &str = "COALESCE(c.nome, pc.nome, cc.nome, c.numero, cc.numero, substr(c.jid, 1, instr(c.jid, '@') - 1))";

/// Junções que a [`EXPR_NOME_CONVERSA`] usa.
pub(crate) const JUNCOES_CONVERSA: &str = "
		LEFT JOIN contatos cc ON cc.jid = c.jid
		LEFT JOIN contatos pc ON pc.jid = COALESCE(c.numero, cc.numero) || '@s.whatsapp.net'";

impl Historico {
    /// A lista principal (ou a das arquivadas) na ordem do WhatsApp: fixadas primeiro (a fixada
    /// por último no topo), depois as mais recentes. Ficam de fora status, listas de transmissão,
    /// canais, comunidades e conversas sem mensagem (o WhatsApp também esconde grupos antigos
    /// sem mensagem).
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::Sqlite`] quando a consulta falha.
    pub fn listar_conversas(&self, arquivadas: bool) -> Result<Vec<ResumoConversa>, ErroHistorico> {
        let conexao = self.conexao();
        listar_resumos(
            &conexao,
            "
		WHERE c.arquivada = ? AND c.jid NOT LIKE '%@broadcast' AND c.jid NOT LIKE '%@newsletter'
		  AND u.seq IS NOT NULL AND c.eh_comunidade = 0
		ORDER BY c.fixada_em IS NULL, c.fixada_em DESC, COALESCE(c.ultima_em, 0) DESC",
            params![arquivadas],
        )
    }

    /// O resumo de uma conversa.
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::NaoEncontrado`] quando a conversa não existe e [`ErroHistorico::Sqlite`]
    /// quando a consulta falha.
    pub fn resumo_de(&self, jid: &str) -> Result<ResumoConversa, ErroHistorico> {
        let conexao = self.conexao();
        Ok(conexao.query_row(
            &format!("{} WHERE c.jid = ?", consulta_resumo()),
            [jid],
            ler_resumo,
        )?)
    }

    /// Conta as conversas arquivadas que aparecem na lista de arquivadas.
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::Sqlite`] quando a consulta falha.
    pub fn contar_arquivadas(&self) -> Result<i64, ErroHistorico> {
        Ok(self.conexao().query_row(
            "SELECT count(*) FROM conversas c
		WHERE c.arquivada = 1 AND c.jid NOT LIKE '%@broadcast' AND c.jid NOT LIKE '%@newsletter'
		  AND EXISTS (SELECT 1 FROM mensagens m WHERE m.conversa = c.jid)",
            [],
            |l| l.get(0),
        )?)
    }

    /// Até `limite` mensagens da conversa, das mais recentes para as mais antigas, anteriores à
    /// mensagem `antes_seq` (0 = as últimas). A ordem é pelo horário, porque o histórico
    /// inicial chega fora de ordem. Vêm com reações, votos e menções.
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::Sqlite`] quando a consulta falha.
    pub fn listar_mensagens(
        &self,
        conversa: &str,
        antes_seq: i64,
        limite: usize,
    ) -> Result<Vec<MensagemUI>, ErroHistorico> {
        let conexao = self.conexao();
        let limite = limite_sql(limite);
        let lidas = if antes_seq == 0 {
            ler_mensagens(
                &conexao,
                &format!(
                    "{}
			WHERE m.conversa = ? ORDER BY m.em DESC, m.seq DESC LIMIT ?",
                    consulta_mensagem()
                ),
                params![conversa, limite],
            )?
        } else {
            ler_mensagens(
                &conexao,
                &format!(
                    "{}
			JOIN mensagens ref ON ref.seq = ?
			WHERE m.conversa = ? AND (m.em < ref.em OR (m.em = ref.em AND m.seq < ref.seq))
			ORDER BY m.em DESC, m.seq DESC LIMIT ?",
                    consulta_mensagem()
                ),
                params![antes_seq, conversa, limite],
            )?
        };
        completar(&conexao, conversa, lidas)
    }

    /// Uma mensagem da conversa, com reações, votos e menções.
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::NaoEncontrado`] quando a mensagem não existe e [`ErroHistorico::Sqlite`]
    /// quando a consulta falha.
    pub fn mensagem_por_id(&self, conversa: &str, id: &str) -> Result<MensagemUI, ErroHistorico> {
        mensagem_por_id_em(&self.conexao(), conversa, id)
    }

    /// Os itens do álbum `album` (o id da mensagem que os junta), na ordem de envio; vazio quando
    /// ele não é de um álbum da conversa.
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::Sqlite`] quando a consulta falha.
    pub fn itens_do_album(
        &self,
        conversa: &str,
        album: &str,
    ) -> Result<Vec<String>, ErroHistorico> {
        let conexao = self.conexao();
        // O `instr` só adianta o descarte: quem decide é a mensagem decodificada.
        let mut comando = conexao.prepare(
            "SELECT id, bruto FROM mensagens
		WHERE conversa = ? AND tipo IN ('imagem', 'video') AND instr(bruto, CAST(? AS BLOB)) > 0
		ORDER BY em, seq",
        )?;
        let candidatas: Vec<(String, Vec<u8>)> = comando
            .query_map(params![conversa, album], |l| Ok((l.get(0)?, l.get(1)?)))?
            .collect::<Result<_, _>>()?;
        Ok(candidatas
            .into_iter()
            .filter(|(_, bruto)| {
                midia::decodificar(bruto).is_some_and(|m| midia::album_da_mensagem(&m) == album)
            })
            .map(|(id, _)| id)
            .collect())
    }

    /// As mensagens de outros depois da última leitura (para os recibos), da mais antiga para a
    /// mais recente, sem as linhas de chamada, que só existem aqui.
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::Sqlite`] quando a consulta falha.
    pub fn nao_lidas_de(&self, conversa: &str) -> Result<Vec<ChaveMensagem>, ErroHistorico> {
        let conexao = self.conexao();
        let mut comando = conexao.prepare(&format!(
            "SELECT m.id, COALESCE(m.remetente, ''), m.em FROM mensagens m JOIN conversas c ON c.jid = m.conversa
		WHERE m.conversa = ? AND m.de_mim = 0 AND m.em > c.lida_ate AND m.tipo <> '{TIPO_CHAMADA}' ORDER BY m.em",
        ))?;
        let chaves = comando
            .query_map([conversa], |l| {
                Ok(ChaveMensagem {
                    id: l.get(0)?,
                    remetente: l.get(1)?,
                    de_mim: false,
                    em: l.get(2)?,
                })
            })?
            .collect::<Result<_, _>>()?;
        Ok(chaves)
    }

    /// A mensagem mais recente da conversa (o app state pede a chave dela), sem os avisos de
    /// sistema e as linhas de chamada, que só existem aqui.
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::Sqlite`] quando a consulta falha.
    pub fn ultima_mensagem(&self, conversa: &str) -> Result<Option<ChaveMensagem>, ErroHistorico> {
        mensagem_na_ponta(&self.conexao(), conversa, "DESC")
    }

    /// A mensagem mais antiga da conversa (o pedido de mensagens anteriores ao celular parte
    /// dela), sem os avisos de sistema e as linhas de chamada.
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::Sqlite`] quando a consulta falha.
    pub fn primeira_mensagem(
        &self,
        conversa: &str,
    ) -> Result<Option<ChaveMensagem>, ErroHistorico> {
        mensagem_na_ponta(&self.conexao(), conversa, "ASC")
    }

    /// "Nova conversa": agenda e conversas, por nome ou número, até `limite`.
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::Sqlite`] quando a consulta falha.
    pub fn buscar_contatos(&self, q: &str, limite: usize) -> Result<Vec<Contato>, ErroHistorico> {
        let candidatos = candidatos_em(&self.conexao())?;
        Ok(destino::filtrar(q, &candidatos, limite))
    }

    /// Procura no texto de todas as conversas, sem diferenciar acento e maiúscula, das
    /// mensagens mais recentes para as mais antigas. Cada palavra vale como prefixo.
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::Sqlite`] quando a consulta falha.
    pub fn buscar(&self, q: &str, limite: usize) -> Result<Vec<ResultadoBusca>, ErroHistorico> {
        buscar_em(&self.conexao(), q, "", limite)
    }

    /// Nome de exibição de um contato: a agenda, senão o push name, senão `+<número>`.
    pub fn nome_de(&self, jid: &str) -> String {
        nome_de_em(&self.conexao(), jid)
    }

    /// Os grupos de uma comunidade de que a conta participa, o de avisos primeiro.
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::Sqlite`] quando a consulta falha.
    pub fn grupos_da_comunidade(
        &self,
        comunidade: &str,
    ) -> Result<Vec<ResumoConversa>, ErroHistorico> {
        let conexao = self.conexao();
        listar_resumos(
            &conexao,
            " WHERE c.comunidade = ?
		ORDER BY c.eh_avisos DESC, COALESCE(c.ultima_em, 0) DESC",
            params![comunidade],
        )
    }
}

/// A consulta do resumo de conversa, com o autor da última mensagem.
pub(crate) fn consulta_resumo() -> String {
    format!(
        "
	SELECT c.jid, {EXPR_NOME_CONVERSA}, c.tipo, COALESCE(c.numero, cc.numero, ''), COALESCE(c.foto_id, ''),
		COALESCE(c.ultima_em, 0),
		COALESCE(u.texto, ''), COALESCE(u.tipo, ''), COALESCE({autor}, ''), COALESCE(u.estado, ''),
		COALESCE(u.de_mim, 0), COALESCE(u.apagada, 0),
		(SELECT count(*) FROM mensagens n WHERE n.conversa = c.jid AND n.de_mim = 0 AND n.em > c.lida_ate
			AND {CONTA_COMO_NAO_LIDA}),
		c.marcada_nao_lida, c.arquivada, c.favorita, COALESCE(c.fixada_em, 0), COALESCE(c.silenciada_ate, 0),
		COALESCE(c.comunidade, ''), COALESCE(com.nome, ''), c.eh_avisos, c.so_admins, c.sou_admin, c.saiu,
		c.temporarias
	FROM conversas c{JUNCOES_CONVERSA}
	LEFT JOIN conversas com ON com.jid = c.comunidade
	LEFT JOIN mensagens u ON u.seq = (SELECT seq FROM mensagens WHERE conversa = c.jid ORDER BY em DESC, seq DESC LIMIT 1)
	LEFT JOIN contatos ua ON ua.jid = u.remetente
	LEFT JOIN contatos uan ON uan.jid = ua.numero || '@s.whatsapp.net'",
        autor = expr_autor("u", "ua", "uan")
    )
}

/// Resumos de conversa pela consulta do resumo mais o `WHERE` e o `ORDER BY` de quem chama.
pub(crate) fn listar_resumos(
    conexao: &Connection,
    filtro: &str,
    argumentos: impl rusqlite::Params,
) -> Result<Vec<ResumoConversa>, ErroHistorico> {
    let mut comando = conexao.prepare(&format!("{}{filtro}", consulta_resumo()))?;
    let resumos = comando
        .query_map(argumentos, ler_resumo)?
        .collect::<Result<_, _>>()?;
    Ok(resumos)
}

fn ler_resumo(l: &Row<'_>) -> rusqlite::Result<ResumoConversa> {
    Ok(ResumoConversa {
        jid: l.get(0)?,
        nome: l.get(1)?,
        tipo: l.get(2)?,
        numero: l.get(3)?,
        foto_id: l.get(4)?,
        ultima_em: l.get(5)?,
        ultima_texto: l.get(6)?,
        ultima_tipo: l.get(7)?,
        ultima_autor: l.get(8)?,
        ultima_estado: l.get(9)?,
        ultima_de_mim: l.get::<_, i64>(10)? == 1,
        ultima_apagada: l.get::<_, i64>(11)? == 1,
        nao_lidas: l.get(12)?,
        marcada_nao_lida: l.get::<_, i64>(13)? == 1,
        arquivada: l.get::<_, i64>(14)? == 1,
        favorita: l.get::<_, i64>(15)? == 1,
        fixada_em: l.get(16)?,
        silenciada_ate: l.get(17)?,
        comunidade: l.get(18)?,
        comunidade_nome: l.get(19)?,
        eh_avisos: l.get::<_, i64>(20)? == 1,
        so_admins: l.get::<_, i64>(21)? == 1,
        sou_admin: l.get::<_, i64>(22)? == 1,
        saiu: l.get::<_, i64>(23)? == 1,
        temporarias: l.get(24)?,
    })
}

/// Autor de uma mensagem: "Você" para as minhas, senão a agenda do telefone, o push name, o
/// número, o usuário do JID ou "Desconhecido".
pub(crate) fn expr_autor(m: &str, ct: &str, pn: &str) -> String {
    format!(
        "CASE WHEN {m}.de_mim = 1 THEN 'Você' ELSE COALESCE({pn}.nome, {ct}.nome, {ct}.numero,
		substr({m}.remetente, 1, instr({m}.remetente, '@') - 1), 'Desconhecido') END"
    )
}

/// A consulta da mensagem, com a citada (`q`) e os autores das duas.
pub(crate) fn consulta_mensagem() -> String {
    format!(
        "
	SELECT m.seq, m.conversa, m.id, COALESCE(m.remetente, ''), {autor}, m.de_mim, m.em, m.tipo,
		COALESCE(m.texto, ''), COALESCE(m.estado, ''), m.editada, m.apagada, COALESCE(m.cita_id, ''), m.bruto,
		q.id, {autor_citada}, COALESCE(q.texto, ''), q.tipo, q.de_mim, q.apagada, m.favorita,
		ch.situacao, ch.duracao, ch.transcricao IS NOT NULL, COALESCE(ch.video, 0)
	FROM mensagens m
	LEFT JOIN contatos ct ON ct.jid = m.remetente
	LEFT JOIN contatos pn ON pn.jid = ct.numero || '@s.whatsapp.net'
	LEFT JOIN mensagens q ON q.conversa = m.conversa AND q.id = m.cita_id
	LEFT JOIN contatos qt ON qt.jid = q.remetente
	LEFT JOIN contatos qn ON qn.jid = qt.numero || '@s.whatsapp.net'
	LEFT JOIN chamadas ch ON ch.conversa = m.conversa AND ch.id = m.id",
        autor = expr_autor("m", "ct", "pn"),
        autor_citada = expr_autor("q", "qt", "qn"),
    )
}

/// Mensagem lida do banco, com os JIDs mencionados (para os nomes, resolvidos depois).
pub(crate) struct MensagemLida {
    pub(crate) mensagem: MensagemUI,
    pub(crate) mencionados: Vec<String>,
}

/// Lê as mensagens da consulta (a [`consulta_mensagem`] com o filtro de quem chama).
pub(crate) fn ler_mensagens(
    conexao: &Connection,
    consulta: &str,
    argumentos: impl rusqlite::Params,
) -> Result<Vec<MensagemLida>, ErroHistorico> {
    let mut comando = conexao.prepare(consulta)?;
    let lidas = comando
        .query_map(argumentos, ler_mensagem)?
        .collect::<Result<_, _>>()?;
    Ok(lidas)
}

fn ler_mensagem(l: &Row<'_>) -> rusqlite::Result<MensagemLida> {
    let apagada = l.get::<_, i64>(11)? == 1;
    let cita_id: String = l.get(12)?;
    let bruto: Option<Vec<u8>> = l.get(13)?;
    let bruto = bruto.unwrap_or_default();
    let mut mensagem = MensagemUI {
        seq: l.get(0)?,
        conversa: l.get(1)?,
        id: l.get(2)?,
        remetente: l.get(3)?,
        autor: l.get(4)?,
        de_mim: l.get::<_, i64>(5)? == 1,
        em: l.get(6)?,
        tipo: l.get(7)?,
        texto: l.get(8)?,
        estado: l.get(9)?,
        editada: l.get::<_, i64>(10)? == 1,
        apagada,
        favorita: l.get::<_, i64>(20)? == 1,
        ..MensagemUI::default()
    };
    let situacao: Option<String> = l.get(21)?;
    if let Some(situacao) = situacao {
        mensagem.chamada = Some(ChamadaUI {
            situacao,
            duracao: l.get(22)?,
            transcricao: l.get::<_, i64>(23)? == 1,
            video: l.get::<_, i64>(24)? == 1,
        });
    }
    let mut mencionados = Vec::new();
    if !apagada && let Some(m) = midia::decodificar(&bruto) {
        mensagem.midia = midia::descrever_mensagem(&m);
        mencionados = midia::mencoes_da_mensagem(&m);
        mensagem.menciona_todos = midia::menciona_todos_na_mensagem(&m);
        mensagem.album = midia::album_da_mensagem(&m);
    }
    if !cita_id.is_empty() && !apagada {
        let q_id: Option<String> = l.get(14)?;
        let q_autor: Option<String> = l.get(15)?;
        let q_texto: Option<String> = l.get(16)?;
        let q_tipo: Option<String> = l.get(17)?;
        let q_de_mim: Option<i64> = l.get(18)?;
        let q_apagada: Option<i64> = l.get(19)?;
        let mut cita = Citacao {
            id: cita_id.clone(),
            autor: q_autor.unwrap_or_default(),
            texto: limitar_citacao(&q_texto.unwrap_or_default()),
            tipo: q_tipo.unwrap_or_default(),
            de_mim: q_de_mim == Some(1),
        };
        if q_id.is_none() {
            if let Some(reserva) = citacao_do_payload(&bruto, &cita_id) {
                cita = reserva;
            }
        } else if q_apagada == Some(1) {
            cita.texto = "[Mensagem apagada]".to_owned();
        }
        mensagem.cita = Some(cita);
    }
    Ok(MensagemLida {
        mensagem,
        mencionados,
    })
}

/// Junta reações, votos e menções às mensagens da conversa.
pub(crate) fn completar(
    conexao: &Connection,
    conversa: &str,
    lidas: Vec<MensagemLida>,
) -> Result<Vec<MensagemUI>, ErroHistorico> {
    let (mut mensagens, mencionados) = separar(lidas);
    anexar_reacoes(conexao, conversa, &mut mensagens)?;
    anexar_votos(conexao, conversa, &mut mensagens)?;
    anexar_mencoes(conexao, &mut mensagens, &mencionados);
    Ok(mensagens)
}

/// Só as menções (as listas que não são de uma conversa só não trazem reações nem votos).
pub(crate) fn so_mencoes(conexao: &Connection, lidas: Vec<MensagemLida>) -> Vec<MensagemUI> {
    let (mut mensagens, mencionados) = separar(lidas);
    anexar_mencoes(conexao, &mut mensagens, &mencionados);
    mensagens
}

/// As mensagens e, na mesma ordem, os JIDs que cada uma menciona.
fn separar(lidas: Vec<MensagemLida>) -> (Vec<MensagemUI>, Vec<Vec<String>>) {
    lidas
        .into_iter()
        .map(|l| (l.mensagem, l.mencionados))
        .unzip()
}

pub(crate) fn mensagem_por_id_em(
    conexao: &Connection,
    conversa: &str,
    id: &str,
) -> Result<MensagemUI, ErroHistorico> {
    let lida = conexao.query_row(
        &format!("{} WHERE m.conversa = ? AND m.id = ?", consulta_mensagem()),
        params![conversa, id],
        ler_mensagem,
    )?;
    let mut mensagens = completar(conexao, conversa, vec![lida])?;
    mensagens.pop().ok_or(ErroHistorico::NaoEncontrado)
}

/// Reações às mensagens. A dada ao álbum inteiro aponta para a mensagem que o junta, que não fica
/// no histórico: vai em cada item dele.
fn anexar_reacoes(
    conexao: &Connection,
    conversa: &str,
    mensagens: &mut [MensagemUI],
) -> Result<(), ErroHistorico> {
    if mensagens.is_empty() {
        return Ok(());
    }
    let mut posicoes: HashMap<String, Vec<usize>> = HashMap::new();
    for (i, m) in mensagens.iter().enumerate() {
        posicoes.entry(m.id.clone()).or_default().push(i);
        if !m.album.is_empty() {
            posicoes.entry(m.album.clone()).or_default().push(i);
        }
    }
    let marcas = vec!["?"; posicoes.len()].join(",");
    let argumentos = std::iter::once(conversa).chain(posicoes.keys().map(String::as_str));
    let mut comando = conexao.prepare(&format!(
        "SELECT mensagem_id, remetente, emoji, em FROM reacoes
		WHERE conversa = ? AND mensagem_id IN ({marcas}) ORDER BY em"
    ))?;
    let reacoes: Vec<(String, Reacao)> = comando
        .query_map(params_from_iter(argumentos), |l| {
            Ok((
                l.get(0)?,
                Reacao {
                    remetente: l.get(1)?,
                    emoji: l.get(2)?,
                    em: l.get(3)?,
                },
            ))
        })?
        .collect::<Result<_, _>>()?;
    for (mensagem_id, reacao) in reacoes {
        for &i in posicoes.get(&mensagem_id).into_iter().flatten() {
            mensagens[i].reacoes.push(reacao.clone());
        }
    }
    Ok(())
}

fn anexar_votos(
    conexao: &Connection,
    conversa: &str,
    mensagens: &mut [MensagemUI],
) -> Result<(), ErroHistorico> {
    // Enquetes gravadas antes da v4 têm tipo "outro"; a descrição vem do bruto.
    let enquetes: HashMap<String, usize> = mensagens
        .iter()
        .enumerate()
        .filter(|(_, m)| {
            m.tipo == "enquete" || m.midia.as_ref().is_some_and(|x| x.enquete.is_some())
        })
        .map(|(i, m)| (m.id.clone(), i))
        .collect();
    if enquetes.is_empty() {
        return Ok(());
    }
    let marcas = vec!["?"; enquetes.len()].join(",");
    let argumentos = std::iter::once(conversa).chain(enquetes.keys().map(String::as_str));
    let mut comando = conexao.prepare(&format!(
        "SELECT enquete_id, votante, opcoes, em FROM votos
		WHERE conversa = ? AND enquete_id IN ({marcas}) ORDER BY em"
    ))?;
    let votos: Vec<(String, String, String, i64)> = comando
        .query_map(params_from_iter(argumentos), |l| {
            Ok((l.get(0)?, l.get(1)?, l.get(2)?, l.get(3)?))
        })?
        .collect::<Result<_, _>>()?;
    for (enquete_id, votante, opcoes, em) in votos {
        // Voto com opções ilegíveis fica de fora.
        let Ok(opcoes) = serde_json::from_str::<Option<Vec<String>>>(&opcoes) else {
            continue;
        };
        let nome = nome_de_em(conexao, &votante);
        if let Some(&i) = enquetes.get(&enquete_id) {
            mensagens[i].votos.push(Voto {
                votante,
                nome,
                opcoes: opcoes.unwrap_or_default(),
                em,
            });
        }
    }
    Ok(())
}

/// Resolve os nomes das pessoas mencionadas; sem nome na agenda, fica o `@número`, como no
/// WhatsApp.
fn anexar_mencoes(conexao: &Connection, mensagens: &mut [MensagemUI], mencionados: &[Vec<String>]) {
    for (mensagem, jids) in mensagens.iter_mut().zip(mencionados) {
        for jid in jids {
            let usuario = usuario_do_jid(jid);
            let nome = nome_de_em(conexao, jid);
            if nome.is_empty() || nome == format!("+{usuario}") {
                continue;
            }
            mensagem.mencoes.insert(usuario.to_owned(), nome);
        }
    }
}

pub(crate) fn nome_de_em(conexao: &Connection, jid: &str) -> String {
    let nome: Option<Option<String>> = conexao
        .query_row(
            "SELECT COALESCE(pn.nome, ct.nome, '+' || ct.numero)
		FROM contatos ct LEFT JOIN contatos pn ON pn.jid = ct.numero || '@s.whatsapp.net'
		WHERE ct.jid = ?",
            [jid],
            |l| l.get(0),
        )
        .optional()
        .ok()
        .flatten();
    match nome.flatten() {
        Some(nome) if !nome.is_empty() => nome,
        _ => format!("+{}", usuario_do_jid(jid)),
    }
}

/// A parte do JID antes do `@` (o JID inteiro quando não tem `@`).
fn usuario_do_jid(jid: &str) -> &str {
    jid.split_once('@').map_or(jid, |(usuario, _)| usuario)
}

fn mensagem_na_ponta(
    conexao: &Connection,
    conversa: &str,
    ordem: &str,
) -> Result<Option<ChaveMensagem>, ErroHistorico> {
    Ok(conexao
        .query_row(
            &format!(
                "SELECT id, COALESCE(remetente, ''), de_mim, em FROM mensagens
		WHERE conversa = ? AND tipo NOT IN ('sistema', '{TIPO_CHAMADA}') ORDER BY em {ordem}, seq {ordem} LIMIT 1"
            ),
            [conversa],
            |l| {
                Ok(ChaveMensagem {
                    id: l.get(0)?,
                    remetente: l.get(1)?,
                    de_mim: l.get::<_, i64>(2)? == 1,
                    em: l.get(3)?,
                })
            },
        )
        .optional()?)
}

/// Termos seguros para o FTS5: cada palavra entre aspas e com prefixo (a busca enquanto
/// digita), sem a sintaxe de operadores.
pub(crate) fn termos_fts(q: &str) -> String {
    let separador = |c: char| {
        !(c == '-'
            || c == '_'
            || c == '\''
            || c.general_category_group() == GeneralCategoryGroup::Letter
            || c.general_category() == GeneralCategory::DecimalNumber)
    };
    q.split(separador)
        .map(|p| p.replace('"', ""))
        .map(|p| p.trim_matches(['-', '\'']).to_owned())
        .filter(|p| !p.is_empty())
        .map(|p| format!("\"{p}\"*"))
        .collect::<Vec<_>>()
        .join(" ")
}

pub(crate) fn buscar_em(
    conexao: &Connection,
    q: &str,
    conversa: &str,
    limite: usize,
) -> Result<Vec<ResultadoBusca>, ErroHistorico> {
    let termos = termos_fts(q);
    if termos.is_empty() {
        return Ok(Vec::new());
    }
    let mut comando = conexao.prepare(&format!(
        "
		SELECT m.conversa, {EXPR_NOME_CONVERSA}, m.id, {autor}, m.de_mim, m.em, COALESCE(m.texto, '')
		FROM mensagens_fts f
		JOIN mensagens m ON m.seq = f.rowid
		JOIN conversas c ON c.jid = m.conversa{JUNCOES_CONVERSA}
		LEFT JOIN contatos ct ON ct.jid = m.remetente
		LEFT JOIN contatos pn ON pn.jid = ct.numero || '@s.whatsapp.net'
		WHERE mensagens_fts MATCH ?1 AND m.apagada = 0
		  AND m.conversa NOT LIKE '%@broadcast' AND m.conversa NOT LIKE '%@newsletter'
		  AND (?2 = '' OR m.conversa = ?2)
		ORDER BY m.em DESC LIMIT ?3",
        autor = expr_autor("m", "ct", "pn")
    ))?;
    let resultados = comando
        .query_map(params![termos, conversa, limite_sql(limite)], |l| {
            Ok(ResultadoBusca {
                conversa: l.get(0)?,
                conversa_nome: l.get(1)?,
                id: l.get(2)?,
                autor: l.get(3)?,
                de_mim: l.get::<_, i64>(4)? == 1,
                em: l.get(5)?,
                texto: l.get(6)?,
            })
        })?
        .collect::<Result<_, _>>()?;
    Ok(resultados)
}

/// O limite como inteiro do SQLite (o maior possível quando não cabe).
pub(crate) fn limite_sql(limite: usize) -> i64 {
    i64::try_from(limite).unwrap_or(i64::MAX)
}
