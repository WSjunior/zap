//! Estado das conversas, `meta`, entrega, edição, reações, votos e grupos.

use jiff::Timestamp;
use rusqlite::types::Value;
use rusqlite::{Connection, OptionalExtension, params, params_from_iter};

use zap_api::{Reacao, Voto};

use crate::abertura::Historico;
use crate::chamadas::CONTA_COMO_NAO_LIDA;
use crate::erro::ErroHistorico;
use crate::gravacao::{
    Mensagem, numero_do_lid_em, salvar_mensagem_em, tipo_do_jid, vazio_para_nulo,
};

/// O que o WhatsApp informa de um grupo (ou comunidade) de que a conta participa.
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct Grupo {
    pub jid: String,
    pub nome: String,
    /// JID da comunidade do grupo (vazio quando não tem).
    pub comunidade: String,
    pub eh_comunidade: bool,
    pub eh_avisos: bool,
    pub so_admins: bool,
    pub sou_admin: bool,
    /// Mensagens temporárias, em segundos (0 = desligado).
    pub temporarias: u32,
    /// Membros além da própria conta (0 = não se sabe): a mensagem minha fica lida quando todos
    /// leem.
    pub membros: u32,
}

impl Historico {
    /// Escolhe, entre JIDs que representam a mesma conversa (`@lid` e telefone), a linha que a
    /// lista mostra. O app state costuma vir com o telefone e as mensagens com o `@lid`: vence a
    /// linha com a mensagem mais recente, depois qualquer linha existente e por fim o primeiro
    /// candidato (o `@lid` de número conhecido já trocado pelo telefone). Sem candidatos, vazio.
    pub fn resolver_conversa(&self, candidatos: &[&str]) -> String {
        let Some(primeiro) = candidatos.first() else {
            return String::new();
        };
        let conexao = self.conexao();
        let mut primeiro = (*primeiro).to_owned();
        let mut todos = Vec::new();
        for (i, candidato) in candidatos.iter().enumerate() {
            if candidato.is_empty() {
                continue;
            }
            let mut jid = (*candidato).to_owned();
            // Conversa direta pelo @lid fica no telefone (ver unificar_conversas_lid).
            if jid.ends_with("@lid") {
                let numero = numero_do_lid_em(&conexao, &jid);
                if !numero.is_empty() {
                    jid = format!("{numero}@s.whatsapp.net");
                    if i == 0 {
                        primeiro.clone_from(&jid);
                    }
                }
            }
            todos.push(jid.clone());
            if let Some(numero) = jid
                .strip_suffix("@s.whatsapp.net")
                .filter(|n| !n.is_empty())
            {
                todos.extend(lids_do_numero(&conexao, numero));
            }
        }
        let mut melhor: Option<(String, i64)> = None;
        let mut existente: Option<String> = None;
        for jid in todos {
            let linha: Result<(Option<i64>, bool), _> = conexao.query_row(
                "SELECT ultima_em, EXISTS (SELECT 1 FROM mensagens WHERE conversa = ?1)
			FROM conversas WHERE jid = ?1",
                [&jid],
                |l| Ok((l.get(0)?, l.get(1)?)),
            );
            let Ok((ultima, tem_mensagem)) = linha else {
                continue;
            };
            if existente.is_none() {
                existente = Some(jid.clone());
            }
            let ultima = ultima.unwrap_or_default();
            if tem_mensagem && melhor.as_ref().is_none_or(|(_, em)| ultima > *em) {
                melhor = Some((jid, ultima));
            }
        }
        match (melhor, existente) {
            (Some((jid, _)), _) | (None, Some(jid)) => jid,
            (None, None) => primeiro,
        }
    }

    /// Arquiva ou desarquiva a conversa (criando a linha se preciso).
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::Sqlite`] quando a gravação falha.
    pub fn definir_arquivada(&self, jid: &str, sim: bool) -> Result<(), ErroHistorico> {
        self.atualizar_conversa(jid, "arquivada = ?", vec![Value::from(sim)])
    }

    /// Grava quando a conversa foi fixada (ordena as fixadas); `em` 0 desafixa.
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::Sqlite`] quando a gravação falha.
    pub fn definir_fixada(&self, jid: &str, em: i64) -> Result<(), ErroHistorico> {
        self.atualizar_conversa(jid, "fixada_em = ?", vec![zero_para_nulo(em)])
    }

    /// Silencia a conversa: `ate` 0 reativa, -1 silencia para sempre, senão é o fim em segundos
    /// Unix.
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::Sqlite`] quando a gravação falha.
    pub fn definir_silenciada(&self, jid: &str, ate: i64) -> Result<(), ErroHistorico> {
        self.atualizar_conversa(jid, "silenciada_ate = ?", vec![zero_para_nulo(ate)])
    }

    /// Troca o conjunto inteiro de conversas favoritas, como o WhatsApp manda.
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::Sqlite`] quando a transação falha.
    pub fn definir_favoritas(&self, jids: &[String]) -> Result<(), ErroHistorico> {
        let conexao = self.conexao();
        let transacao = conexao.unchecked_transaction()?;
        transacao.execute("UPDATE conversas SET favorita = 0 WHERE favorita = 1", [])?;
        for jid in jids {
            transacao.execute(
                "INSERT INTO conversas (jid, tipo, favorita) VALUES (?, ?, 1)
			ON CONFLICT(jid) DO UPDATE SET favorita = 1",
                params![jid, tipo_do_jid(jid)],
            )?;
        }
        transacao.commit()?;
        Ok(())
    }

    /// Considera lidas todas as mensagens da conversa.
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::Sqlite`] quando a gravação falha.
    pub fn marcar_lida(&self, jid: &str) -> Result<(), ErroHistorico> {
        self.atualizar_conversa(
            jid,
            "lida_ate = MAX(lida_ate, COALESCE(ultima_em, 0)), marcada_nao_lida = 0",
            Vec::new(),
        )
    }

    /// Leitura vinda do celular: lidas até `em`, e desmarca o "não lida".
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::Sqlite`] quando a gravação falha.
    pub fn marcar_lida_ate(&self, jid: &str, em: i64) -> Result<(), ErroHistorico> {
        self.atualizar_conversa(
            jid,
            "lida_ate = MAX(lida_ate, ?), marcada_nao_lida = 0",
            vec![Value::from(em)],
        )
    }

    /// Considera lidas as mensagens até `em` (nunca retrocede).
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::Sqlite`] quando a gravação falha.
    pub fn avancar_lida(&self, jid: &str, em: i64) -> Result<(), ErroHistorico> {
        self.atualizar_conversa(jid, "lida_ate = MAX(lida_ate, ?)", vec![Value::from(em)])
    }

    /// A leitura que o celular manda no histórico (`unreadCount`): lidas todas as recebidas até
    /// `ate`, menos as `nao_lidas` mais recentes. A mensagem que chegou depois de `ate` (ao vivo,
    /// mais nova que o lote) não muda; com menos recebidas que `nao_lidas`, nada muda.
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::Sqlite`] quando a consulta ou a gravação falha.
    pub fn ler_pelo_celular(
        &self,
        jid: &str,
        nao_lidas: u32,
        ate: i64,
    ) -> Result<(), ErroHistorico> {
        // As mesmas recebidas que a contagem de não lidas conta (a ligação perdida conta), da
        // última não lida (quando há) até a mais nova das lidas.
        let ems: Vec<i64> = {
            let conexao = self.conexao();
            let mut consulta = conexao.prepare(&format!(
                "SELECT n.em FROM mensagens n WHERE n.conversa = ? AND n.de_mim = 0 AND n.em <= ?
			AND {CONTA_COMO_NAO_LIDA} ORDER BY n.em DESC, n.seq DESC LIMIT ? OFFSET ?"
            ))?;
            let (limite, pulo) = if nao_lidas == 0 {
                (1, 0)
            } else {
                (2, nao_lidas - 1)
            };
            consulta
                .query_map(params![jid, ate, limite, pulo], |l| l.get(0))?
                .collect::<Result<_, _>>()?
        };
        let (ultima_nao_lida, lida) = match ems[..] {
            [lida] if nao_lidas == 0 => (None, lida),
            [ultima, lida] => (Some(ultima), lida),
            _ => return Ok(()),
        };
        // A leitura vai em segundos: a lida do mesmo segundo da última não lida volta a contar,
        // para nenhuma não lida sumir.
        let ate_onde = if ultima_nao_lida == Some(lida) {
            lida - 1
        } else {
            lida
        };
        self.avancar_lida(jid, ate_onde)
    }

    /// O "Marcar como não lida" do WhatsApp: não mexe em `lida_ate`.
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::Sqlite`] quando a gravação falha.
    pub fn marcar_nao_lida(&self, jid: &str) -> Result<(), ErroHistorico> {
        self.atualizar_conversa(jid, "marcada_nao_lida = 1", Vec::new())
    }

    /// Grava a foto de perfil em cache; `foto_id` vazio = sem foto.
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::Sqlite`] quando a gravação falha.
    pub fn definir_foto(&self, jid: &str, foto_id: &str, em: i64) -> Result<(), ErroHistorico> {
        let foto = vazio_para_nulo(foto_id).map_or(Value::Null, |f| Value::from(f.to_owned()));
        self.atualizar_conversa(
            jid,
            "foto_id = ?, foto_buscada_em = ?",
            vec![foto, Value::from(em)],
        )
    }

    /// Força nova busca da foto, mantendo a atual até lá.
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::Sqlite`] quando a gravação falha.
    pub fn invalidar_foto(&self, jid: &str) -> Result<(), ErroHistorico> {
        self.conexao().execute(
            "UPDATE conversas SET foto_buscada_em = 0 WHERE jid = ?",
            [jid],
        )?;
        Ok(())
    }

    /// Valor da chave em `meta` (vazio quando não existe).
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::Sqlite`] quando a leitura falha.
    pub fn meta(&self, chave: &str) -> Result<String, ErroHistorico> {
        meta_em(&self.conexao(), chave)
    }

    /// Grava a chave em `meta`, trocando o valor anterior.
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::Sqlite`] quando a gravação falha.
    pub fn definir_meta(&self, chave: &str, valor: &str) -> Result<(), ErroHistorico> {
        definir_meta_em(&self.conexao(), chave, valor)
    }

    /// Avança o estado de entrega das mensagens minhas (enviada, entregue, lida); nunca regride,
    /// e "erro" só substitui "enviada". Devolve quantas mensagens mudaram.
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::Sqlite`] quando a gravação falha.
    pub fn atualizar_estado(
        &self,
        conversa: &str,
        ids: &[String],
        estado: &str,
    ) -> Result<usize, ErroHistorico> {
        let conexao = self.conexao();
        let mut mudaram = 0;
        if estado == "erro" {
            let mut atualizar = conexao.prepare(
                "UPDATE mensagens SET estado = 'erro'
				WHERE conversa = ? AND id = ? AND de_mim = 1 AND (estado IS NULL OR estado = 'enviada')",
            )?;
            for id in ids {
                mudaram += atualizar.execute(params![conversa, id])?;
            }
        } else {
            let mut atualizar = conexao.prepare(
                "UPDATE mensagens SET estado = ?1
				WHERE conversa = ?2 AND id = ?3 AND de_mim = 1 AND
				(CASE COALESCE(estado, '') WHEN 'enviada' THEN 1 WHEN 'entregue' THEN 2 WHEN 'lida' THEN 3 ELSE 0 END) <
				(CASE ?1 WHEN 'enviada' THEN 1 WHEN 'entregue' THEN 2 WHEN 'lida' THEN 3 ELSE 0 END)",
            )?;
            for id in ids {
                mudaram += atualizar.execute(params![estado, conversa, id])?;
            }
        }
        Ok(mudaram)
    }

    /// Troca o texto da mensagem e marca como editada.
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::Sqlite`] quando a gravação falha.
    pub fn editar_mensagem(
        &self,
        conversa: &str,
        id: &str,
        texto: &str,
    ) -> Result<(), ErroHistorico> {
        self.conexao().execute(
            "UPDATE mensagens SET texto = ?, editada = 1 WHERE conversa = ? AND id = ?",
            params![vazio_para_nulo(texto), conversa, id],
        )?;
        Ok(())
    }

    /// Registra a revogação ("Esta mensagem foi apagada"): somem o texto e a mídia.
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::Sqlite`] quando a gravação falha.
    pub fn apagar_mensagem(&self, conversa: &str, id: &str) -> Result<(), ErroHistorico> {
        self.conexao().execute(
            "UPDATE mensagens SET texto = NULL, bruto = NULL, apagada = 1
		WHERE conversa = ? AND id = ?",
            params![conversa, id],
        )?;
        Ok(())
    }

    /// Grava a reação de um participante a uma mensagem; emoji vazio remove. Reação mais antiga
    /// que a gravada não a substitui.
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::Sqlite`] quando a gravação falha.
    pub fn salvar_reacao(
        &self,
        conversa: &str,
        mensagem_id: &str,
        reacao: &Reacao,
    ) -> Result<(), ErroHistorico> {
        let conexao = self.conexao();
        if reacao.emoji.is_empty() {
            conexao.execute(
                "DELETE FROM reacoes WHERE conversa = ? AND mensagem_id = ? AND remetente = ?",
                params![conversa, mensagem_id, reacao.remetente],
            )?;
        } else {
            conexao.execute(
                "INSERT INTO reacoes (conversa, mensagem_id, remetente, emoji, em)
		VALUES (?, ?, ?, ?, ?)
		ON CONFLICT(conversa, mensagem_id, remetente) DO UPDATE SET emoji = excluded.emoji, em = excluded.em
		WHERE excluded.em >= reacoes.em",
                params![conversa, mensagem_id, reacao.remetente, reacao.emoji, reacao.em],
            )?;
        }
        Ok(())
    }

    /// A mensagem serializada (`None` quando não há mensagem ou bruto), para citar e baixar mídia.
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::Sqlite`] quando a leitura falha.
    pub fn bruto_de(&self, conversa: &str, id: &str) -> Result<Option<Vec<u8>>, ErroHistorico> {
        let bruto: Option<Option<Vec<u8>>> = self
            .conexao()
            .query_row(
                "SELECT bruto FROM mensagens WHERE conversa = ? AND id = ?",
                params![conversa, id],
                |l| l.get(0),
            )
            .optional()?;
        Ok(bruto.flatten())
    }

    /// Conta as conversas fixadas visíveis na lista (o WhatsApp permite três).
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::Sqlite`] quando a leitura falha.
    pub fn contar_fixadas(&self) -> Result<i64, ErroHistorico> {
        Ok(self.conexao().query_row(
            "SELECT count(*) FROM conversas c WHERE c.fixada_em IS NOT NULL
		AND EXISTS (SELECT 1 FROM mensagens m WHERE m.conversa = c.jid)",
            [],
            |l| l.get(0),
        )?)
    }

    /// O ID da foto em cache e quando foi buscada (vazio e 0 quando nunca).
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::Sqlite`] quando a leitura falha.
    pub fn foto_de(&self, jid: &str) -> Result<(String, i64), ErroHistorico> {
        foto_de_em(&self.conexao(), jid)
    }

    /// Troca a mensagem original guardada (novo caminho da mídia depois do reenvio).
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::Sqlite`] quando a gravação falha.
    pub fn atualizar_bruto(
        &self,
        conversa: &str,
        id: &str,
        bruto: &[u8],
    ) -> Result<(), ErroHistorico> {
        self.conexao().execute(
            "UPDATE mensagens SET bruto = ? WHERE conversa = ? AND id = ?",
            params![bruto, conversa, id],
        )?;
        Ok(())
    }

    /// Grava o voto do participante numa enquete, trocando o anterior; sem opções, o voto fica
    /// retirado (gravado vazio, com o horário). Voto mais antigo que o gravado não o substitui.
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::Sqlite`] quando a gravação falha.
    pub fn salvar_voto(
        &self,
        conversa: &str,
        enquete_id: &str,
        voto: &Voto,
    ) -> Result<(), ErroHistorico> {
        // A retirada fica gravada com o horário: apagar a linha ressuscitaria um voto mais antigo
        // da mesma pessoa guardado sob o outro endereço (telefone ou @lid).
        let opcoes = serde_json::to_string(&voto.opcoes)?;
        self.conexao().execute(
            "INSERT INTO votos (conversa, enquete_id, votante, opcoes, em) VALUES (?, ?, ?, ?, ?)
		ON CONFLICT(conversa, enquete_id, votante) DO UPDATE SET opcoes = excluded.opcoes, em = excluded.em
		WHERE excluded.em >= votos.em",
            params![conversa, enquete_id, voto.votante, opcoes, voto.em],
        )?;
        Ok(())
    }

    /// Grava os dados de grupo e comunidade, trocando os anteriores (o nome vazio não apaga).
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::Sqlite`] quando a gravação falha.
    pub fn salvar_grupo(&self, grupo: &Grupo) -> Result<(), ErroHistorico> {
        self.conexao().execute(
            "INSERT INTO conversas (jid, nome, tipo, comunidade, eh_comunidade, eh_avisos, so_admins, sou_admin, temporarias, membros)
		VALUES (?, ?, 'grupo', ?, ?, ?, ?, ?, ?, ?)
		ON CONFLICT(jid) DO UPDATE SET nome = COALESCE(excluded.nome, conversas.nome), comunidade = excluded.comunidade,
			eh_comunidade = excluded.eh_comunidade, eh_avisos = excluded.eh_avisos,
			so_admins = excluded.so_admins, sou_admin = excluded.sou_admin, temporarias = excluded.temporarias,
			membros = CASE WHEN excluded.membros > 0 THEN excluded.membros ELSE conversas.membros END",
            params![
                grupo.jid,
                vazio_para_nulo(&grupo.nome),
                vazio_para_nulo(&grupo.comunidade),
                grupo.eh_comunidade,
                grupo.eh_avisos,
                grupo.so_admins,
                grupo.sou_admin,
                grupo.temporarias,
                grupo.membros
            ],
        )?;
        Ok(())
    }

    /// Marca que a conta saiu do grupo (ou foi removida), ou que voltou a participar.
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::Sqlite`] quando a gravação falha.
    pub fn definir_saiu(&self, jid: &str, saiu: bool) -> Result<(), ErroHistorico> {
        self.conexao().execute(
            "UPDATE conversas SET saiu = ? WHERE jid = ?",
            params![saiu, jid],
        )?;
        Ok(())
    }

    /// Grava um aviso de sistema da própria conta ("Você criou o grupo..."), mostrado no meio da
    /// conversa. Conta como mensagem minha: não gera não lida nem notificação. O ID sai do
    /// instante `agora` (`zap-aviso-<nanossegundos>`). Devolve o ID.
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::Sqlite`] quando a gravação falha.
    pub fn salvar_aviso(
        &self,
        conversa: &str,
        texto: &str,
        em: i64,
        agora: Timestamp,
    ) -> Result<String, ErroHistorico> {
        let id = format!("zap-aviso-{}", agora.as_nanosecond());
        let aviso = Mensagem {
            conversa: conversa.to_owned(),
            id: id.clone(),
            de_mim: true,
            em,
            tipo: "sistema".to_owned(),
            texto: texto.to_owned(),
            ..Mensagem::default()
        };
        let conexao = self.conexao();
        let transacao = conexao.unchecked_transaction()?;
        salvar_mensagem_em(&transacao, &aviso, None)?;
        transacao.commit()?;
        Ok(id)
    }

    /// Acerta o "saiu" com a lista de grupos em que a conta está de fato: os que vieram voltam a
    /// participar; os outros grupos do banco ficam como saídos.
    ///
    /// # Errors
    ///
    /// [`ErroHistorico::Sqlite`] quando a transação falha.
    pub fn conciliar_grupos(&self, participando: &[String]) -> Result<(), ErroHistorico> {
        let conexao = self.conexao();
        let transacao = conexao.unchecked_transaction()?;
        transacao.execute(
            "UPDATE conversas SET saiu = 1 WHERE tipo = 'grupo' AND jid LIKE '%@g.us'",
            [],
        )?;
        for jid in participando {
            transacao.execute("UPDATE conversas SET saiu = 0 WHERE jid = ?", [jid])?;
        }
        transacao.commit()?;
        Ok(())
    }

    /// Garante a linha da conversa e aplica o `SET` (os argumentos vêm antes do JID).
    pub(crate) fn atualizar_conversa(
        &self,
        jid: &str,
        set: &str,
        argumentos: Vec<Value>,
    ) -> Result<(), ErroHistorico> {
        atualizar_conversa_em(&self.conexao(), jid, set, argumentos)
    }
}

/// O [`Historico::atualizar_conversa`] pela conexão (ou transação) de quem chama.
pub(crate) fn atualizar_conversa_em(
    conexao: &Connection,
    jid: &str,
    set: &str,
    mut argumentos: Vec<Value>,
) -> Result<(), ErroHistorico> {
    conexao.execute(
        "INSERT INTO conversas (jid, tipo) VALUES (?, ?) ON CONFLICT(jid) DO NOTHING",
        params![jid, tipo_do_jid(jid)],
    )?;
    argumentos.push(Value::from(jid.to_owned()));
    conexao.execute(
        &format!("UPDATE conversas SET {set} WHERE jid = ?"),
        params_from_iter(argumentos),
    )?;
    Ok(())
}

pub(crate) fn meta_em(conexao: &Connection, chave: &str) -> Result<String, ErroHistorico> {
    let valor: Option<Option<String>> = conexao
        .query_row("SELECT valor FROM meta WHERE chave = ?", [chave], |l| {
            l.get(0)
        })
        .optional()?;
    Ok(valor.flatten().unwrap_or_default())
}

pub(crate) fn definir_meta_em(
    conexao: &Connection,
    chave: &str,
    valor: &str,
) -> Result<(), ErroHistorico> {
    conexao.execute(
        "INSERT INTO meta (chave, valor) VALUES (?, ?)
		ON CONFLICT(chave) DO UPDATE SET valor = excluded.valor",
        params![chave, valor],
    )?;
    Ok(())
}

/// Grava `valor` em `chave` só quando a chave ainda não existe (o primeiro registro vale).
pub(crate) fn inserir_meta_se_ausente_em(
    conexao: &Connection,
    chave: &str,
    valor: &str,
) -> Result<(), ErroHistorico> {
    conexao.execute(
        "INSERT INTO meta(chave,valor) VALUES(?,?) ON CONFLICT(chave) DO NOTHING",
        params![chave, valor],
    )?;
    Ok(())
}

pub(crate) fn foto_de_em(conexao: &Connection, jid: &str) -> Result<(String, i64), ErroHistorico> {
    let foto: Option<(Option<String>, Option<i64>)> = conexao
        .query_row(
            "SELECT foto_id, foto_buscada_em FROM conversas WHERE jid = ?",
            [jid],
            |l| Ok((l.get(0)?, l.get(1)?)),
        )
        .optional()?;
    let (id, em) = foto.unwrap_or_default();
    Ok((id.unwrap_or_default(), em.unwrap_or_default()))
}

/// Zero grava nulo.
fn zero_para_nulo(valor: i64) -> Value {
    if valor == 0 {
        Value::Null
    } else {
        Value::from(valor)
    }
}

/// Conversas `@lid` gravadas com esse telefone. Falha de consulta não impede a escolha.
fn lids_do_numero(conexao: &Connection, numero: &str) -> Vec<String> {
    let Ok(mut comando) =
        conexao.prepare("SELECT jid FROM conversas WHERE numero = ? AND jid LIKE '%@lid'")
    else {
        return Vec::new();
    };
    let Ok(linhas) = comando.query_map([numero], |l| l.get::<_, String>(0)) else {
        return Vec::new();
    };
    linhas.filter_map(Result::ok).collect()
}
