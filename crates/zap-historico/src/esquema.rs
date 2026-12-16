//! Esquema do histórico: as migrações, aplicadas numa transação conforme o `PRAGMA user_version`.
//!
//! O texto das DDL v1 a v12 não muda, byte a byte: o SQLite guarda o `CREATE` como foi escrito (e
//! as colunas do `ALTER TABLE` emendadas nele), e o esquema resultante precisa ser igual ao dos
//! bancos criados nas versões anteriores.

use rusqlite::Connection;

use crate::erro::ErroHistorico;

/// Versão gravada em `PRAGMA user_version` depois das migrações.
pub(crate) const VERSAO_ESQUEMA: i64 = 17;

/// As migrações na ordem: a posição `i` leva o banco da versão `i` para a `i + 1`.
pub(crate) const MIGRACOES: [&str; 17] = [
    DDL_V1, DDL_V2, DDL_V3, DDL_V4, DDL_V5, DDL_V6, DDL_V7, DDL_V8, DDL_V9, DDL_V10, DDL_V11,
    DDL_V12, DDL_V13, DDL_V14, DDL_V15, DDL_V16, DDL_V17,
];

const DDL_V1: &str = r#"
CREATE TABLE conversas (
	jid       TEXT PRIMARY KEY,
	nome      TEXT,
	tipo      TEXT NOT NULL,
	numero    TEXT,
	ultima_em INTEGER
);

CREATE TABLE contatos (
	jid    TEXT PRIMARY KEY,
	numero TEXT,
	nome   TEXT
);
CREATE INDEX contatos_numero ON contatos(numero);

-- seq é a chave estável usada pelo índice FTS (rowid explícito não muda em VACUUM).
CREATE TABLE mensagens (
	seq       INTEGER PRIMARY KEY,
	conversa  TEXT NOT NULL,
	id        TEXT NOT NULL,
	remetente TEXT,
	de_mim    INTEGER NOT NULL,
	em        INTEGER NOT NULL,
	tipo      TEXT NOT NULL,
	texto     TEXT,
	cita_id   TEXT,
	UNIQUE (conversa, id)
);
CREATE INDEX mensagens_conversa_em ON mensagens(conversa, em);
CREATE INDEX mensagens_em ON mensagens(em);

CREATE VIRTUAL TABLE mensagens_fts USING fts5(
	texto,
	content = 'mensagens',
	content_rowid = 'seq',
	tokenize = 'unicode61 remove_diacritics 2'
);

CREATE TRIGGER mensagens_ai AFTER INSERT ON mensagens BEGIN
	INSERT INTO mensagens_fts(rowid, texto) VALUES (new.seq, new.texto);
END;
CREATE TRIGGER mensagens_ad AFTER DELETE ON mensagens BEGIN
	INSERT INTO mensagens_fts(mensagens_fts, rowid, texto) VALUES ('delete', old.seq, old.texto);
END;
CREATE TRIGGER mensagens_au AFTER UPDATE ON mensagens BEGIN
	INSERT INTO mensagens_fts(mensagens_fts, rowid, texto) VALUES ('delete', old.seq, old.texto);
	INSERT INTO mensagens_fts(rowid, texto) VALUES (new.seq, new.texto);
END;

-- Visão com nomes resolvidos, para consulta sem JOIN.
CREATE VIEW v_mensagens AS
SELECT
	m.seq,
	m.conversa,
	COALESCE(c.nome, cc.nome, c.numero, substr(m.conversa, 1, instr(m.conversa, '@') - 1)) AS conversa_nome,
	c.tipo AS conversa_tipo,
	m.id,
	m.remetente,
	CASE WHEN m.de_mim = 1 THEN 'eu'
	     ELSE COALESCE(ct.nome, pn.nome, ct.numero, substr(m.remetente, 1, instr(m.remetente, '@') - 1))
	END AS remetente_nome,
	m.de_mim,
	m.em,
	datetime(m.em, 'unixepoch', 'localtime') AS data,
	m.tipo,
	m.texto,
	m.cita_id
FROM mensagens m
LEFT JOIN conversas c ON c.jid = m.conversa
LEFT JOIN contatos cc ON cc.jid = m.conversa
LEFT JOIN contatos ct ON ct.jid = m.remetente
LEFT JOIN contatos pn ON ct.numero IS NOT NULL AND ct.numero <> ''
	AND pn.jid = ct.numero || '@s.whatsapp.net' AND pn.jid <> ct.jid;
"#;

const DDL_V2: &str = r#"
DROP VIEW v_mensagens;
CREATE VIEW v_mensagens AS
SELECT
	m.seq,
	m.conversa,
	COALESCE(c.nome, pc.nome, cc.nome, c.numero, cc.numero,
	         substr(m.conversa, 1, instr(m.conversa, '@') - 1)) AS conversa_nome,
	c.tipo AS conversa_tipo,
	m.id,
	m.remetente,
	CASE WHEN m.de_mim = 1 THEN 'eu'
	     ELSE COALESCE(pn.nome, ct.nome, ct.numero, substr(m.remetente, 1, instr(m.remetente, '@') - 1))
	END AS remetente_nome,
	m.de_mim,
	m.em,
	datetime(m.em, 'unixepoch', 'localtime') AS data,
	m.tipo,
	m.texto,
	m.cita_id
FROM mensagens m
LEFT JOIN conversas c ON c.jid = m.conversa
LEFT JOIN contatos cc ON cc.jid = m.conversa
LEFT JOIN contatos pc ON pc.jid = COALESCE(c.numero, cc.numero) || '@s.whatsapp.net'
LEFT JOIN contatos ct ON ct.jid = m.remetente
LEFT JOIN contatos pn ON pn.jid = ct.numero || '@s.whatsapp.net';
"#;

const DDL_V3: &str = r#"
ALTER TABLE conversas ADD COLUMN arquivada INTEGER NOT NULL DEFAULT 0;
ALTER TABLE conversas ADD COLUMN fixada_em INTEGER;
ALTER TABLE conversas ADD COLUMN silenciada_ate INTEGER;
ALTER TABLE conversas ADD COLUMN favorita INTEGER NOT NULL DEFAULT 0;
ALTER TABLE conversas ADD COLUMN lida_ate INTEGER NOT NULL DEFAULT 0;
ALTER TABLE conversas ADD COLUMN marcada_nao_lida INTEGER NOT NULL DEFAULT 0;
ALTER TABLE conversas ADD COLUMN foto_id TEXT;
ALTER TABLE conversas ADD COLUMN foto_buscada_em INTEGER;
UPDATE conversas SET lida_ate = COALESCE(ultima_em, 0);

ALTER TABLE mensagens ADD COLUMN estado TEXT;
ALTER TABLE mensagens ADD COLUMN editada INTEGER NOT NULL DEFAULT 0;
ALTER TABLE mensagens ADD COLUMN apagada INTEGER NOT NULL DEFAULT 0;
ALTER TABLE mensagens ADD COLUMN bruto BLOB;

CREATE TABLE reacoes (
	conversa    TEXT NOT NULL,
	mensagem_id TEXT NOT NULL,
	remetente   TEXT NOT NULL,
	emoji       TEXT NOT NULL,
	em          INTEGER NOT NULL,
	PRIMARY KEY (conversa, mensagem_id, remetente)
);

CREATE TABLE meta (
	chave TEXT PRIMARY KEY,
	valor TEXT
);

DROP VIEW v_mensagens;
CREATE VIEW v_mensagens AS
SELECT
	m.seq,
	m.conversa,
	COALESCE(c.nome, pc.nome, cc.nome, c.numero, cc.numero,
	         substr(m.conversa, 1, instr(m.conversa, '@') - 1)) AS conversa_nome,
	c.tipo AS conversa_tipo,
	m.id,
	m.remetente,
	CASE WHEN m.de_mim = 1 THEN 'eu'
	     ELSE COALESCE(pn.nome, ct.nome, ct.numero, substr(m.remetente, 1, instr(m.remetente, '@') - 1))
	END AS remetente_nome,
	m.de_mim,
	m.em,
	datetime(m.em, 'unixepoch', 'localtime') AS data,
	m.tipo,
	m.texto,
	m.cita_id,
	m.estado,
	m.editada,
	m.apagada
FROM mensagens m
LEFT JOIN conversas c ON c.jid = m.conversa
LEFT JOIN contatos cc ON cc.jid = m.conversa
LEFT JOIN contatos pc ON pc.jid = COALESCE(c.numero, cc.numero) || '@s.whatsapp.net'
LEFT JOIN contatos ct ON ct.jid = m.remetente
LEFT JOIN contatos pn ON pn.jid = ct.numero || '@s.whatsapp.net';
"#;

const DDL_V4: &str = r#"
CREATE TABLE votos (
	conversa   TEXT NOT NULL,
	enquete_id TEXT NOT NULL,
	votante    TEXT NOT NULL,
	opcoes     TEXT NOT NULL,
	em         INTEGER NOT NULL,
	PRIMARY KEY (conversa, enquete_id, votante)
);
"#;

const DDL_V5: &str = r#"
ALTER TABLE conversas ADD COLUMN comunidade TEXT;
ALTER TABLE conversas ADD COLUMN eh_comunidade INTEGER NOT NULL DEFAULT 0;
ALTER TABLE conversas ADD COLUMN eh_avisos INTEGER NOT NULL DEFAULT 0;
ALTER TABLE conversas ADD COLUMN so_admins INTEGER NOT NULL DEFAULT 0;
ALTER TABLE conversas ADD COLUMN sou_admin INTEGER NOT NULL DEFAULT 0;
"#;

const DDL_V6: &str = r#"
CREATE TABLE agendamentos (
	id          INTEGER PRIMARY KEY,
	conversa    TEXT NOT NULL,
	tipo        TEXT NOT NULL,
	texto       TEXT NOT NULL,
	opcoes      TEXT NOT NULL DEFAULT '[]',
	multipla    INTEGER NOT NULL DEFAULT 0,
	repeticao   TEXT NOT NULL,
	dias        TEXT NOT NULL DEFAULT '[]',
	hora        TEXT NOT NULL DEFAULT '',
	data        INTEGER NOT NULL DEFAULT 0,
	ativo       INTEGER NOT NULL DEFAULT 1,
	proxima     INTEGER NOT NULL DEFAULT 0,
	ultima      INTEGER NOT NULL DEFAULT 0,
	ultimo_erro TEXT NOT NULL DEFAULT ''
);
CREATE INDEX agendamentos_proxima ON agendamentos(ativo, proxima);
"#;

const DDL_V7: &str = r#"ALTER TABLE agendamentos ADD COLUMN previsto INTEGER NOT NULL DEFAULT 0;"#;

const DDL_V8: &str = r#"ALTER TABLE conversas ADD COLUMN saiu INTEGER NOT NULL DEFAULT 0;"#;

const DDL_V9: &str = r#"
ALTER TABLE agendamentos ADD COLUMN conta TEXT NOT NULL DEFAULT 'pessoal' CHECK(conta IN ('pessoal','agentes'));
CREATE TABLE envios (
  id INTEGER PRIMARY KEY,
  em INTEGER NOT NULL,
  origem TEXT NOT NULL,
  agente TEXT NOT NULL DEFAULT '',
  tipo TEXT NOT NULL,
  id_mensagem TEXT NOT NULL DEFAULT '',
  erro TEXT NOT NULL DEFAULT ''
);
CREATE INDEX envios_em ON envios(em);
"#;

const DDL_V10: &str = r#"
CREATE TABLE hermes_entradas (
 seq INTEGER PRIMARY KEY REFERENCES mensagens(seq),
 estado TEXT NOT NULL DEFAULT 'pendente',
 dono TEXT NOT NULL DEFAULT '',
 erro TEXT NOT NULL DEFAULT ''
);
CREATE INDEX hermes_pendentes ON hermes_entradas(estado,seq);
CREATE TABLE hermes_respostas (
 chave TEXT PRIMARY KEY,
 resumo TEXT NOT NULL,
 estado TEXT NOT NULL,
 id TEXT NOT NULL DEFAULT '',
 em INTEGER NOT NULL DEFAULT 0,
 erro TEXT NOT NULL DEFAULT '',
 destino TEXT NOT NULL DEFAULT '',
 descricao TEXT NOT NULL DEFAULT '',
 criada_em INTEGER NOT NULL DEFAULT 0
);"#;

const DDL_V11: &str = r#"
ALTER TABLE mensagens ADD COLUMN favorita INTEGER NOT NULL DEFAULT 0;
CREATE INDEX mensagens_favoritas ON mensagens(em) WHERE favorita = 1;
ALTER TABLE conversas ADD COLUMN temporarias INTEGER NOT NULL DEFAULT 0;
"#;

const DDL_V12: &str = r#"
CREATE TABLE recibos (
	conversa     TEXT NOT NULL,
	mensagem     TEXT NOT NULL,
	participante TEXT NOT NULL,
	estado       TEXT NOT NULL,
	em           INTEGER NOT NULL,
	PRIMARY KEY (conversa, mensagem, participante)
);
"#;

const DDL_V13: &str =
    r#"ALTER TABLE agendamentos ADD COLUMN ultima_mensagem TEXT NOT NULL DEFAULT '';"#;

/// A fila da ponte de agente perde o nome do produto: `hermes_*` vira `agente_*`, o processo que
/// assume o pedido vira `gateway` e cada entrada guarda quem pediu (a marca do pedido de grupo,
/// ou a própria conversa direta). Quem pode pedir passa a vir do `conta.toml`, então as
/// identidades e a marca d'água do grupo saem da `meta`. O agendamento perde o `CHECK` da conta:
/// qualquer conta de agente envia.
const DDL_V14: &str = r#"
ALTER TABLE hermes_entradas RENAME TO agente_entradas;
ALTER TABLE agente_entradas RENAME COLUMN dono TO gateway;
ALTER TABLE agente_entradas ADD COLUMN solicitante TEXT NOT NULL DEFAULT '';
DROP INDEX hermes_pendentes;
CREATE INDEX agente_pendentes ON agente_entradas(estado,seq);
UPDATE agente_entradas SET solicitante = COALESCE(
 (SELECT valor FROM meta WHERE chave = 'hermes_grupo_entrada:' || agente_entradas.seq),
 (SELECT conversa FROM mensagens WHERE seq = agente_entradas.seq AND conversa NOT LIKE '%@g.us'),
 '');
ALTER TABLE hermes_respostas RENAME TO agente_respostas;
UPDATE agente_respostas SET descricao = 'aprovacao:  [Aprovação]' WHERE descricao = 'aprovacao:  [Aprovação Hermes]';
DELETE FROM meta WHERE chave IN ('hermes_dono','hermes_grupo','hermes_grupo_inicio','hermes_grupo_gateway','hermes_grupo_visto')
 OR chave LIKE 'hermes\_grupo\_entrada:%' ESCAPE '\';
UPDATE meta SET chave = 'agente_' || substr(chave, 8) WHERE chave LIKE 'hermes\_%' ESCAPE '\';
CREATE TABLE agendamentos_v14 (
	id              INTEGER PRIMARY KEY,
	conversa        TEXT NOT NULL,
	tipo            TEXT NOT NULL,
	texto           TEXT NOT NULL,
	opcoes          TEXT NOT NULL DEFAULT '[]',
	multipla        INTEGER NOT NULL DEFAULT 0,
	repeticao       TEXT NOT NULL,
	dias            TEXT NOT NULL DEFAULT '[]',
	hora            TEXT NOT NULL DEFAULT '',
	data            INTEGER NOT NULL DEFAULT 0,
	ativo           INTEGER NOT NULL DEFAULT 1,
	proxima         INTEGER NOT NULL DEFAULT 0,
	ultima          INTEGER NOT NULL DEFAULT 0,
	ultimo_erro     TEXT NOT NULL DEFAULT '',
	previsto        INTEGER NOT NULL DEFAULT 0,
	conta           TEXT NOT NULL DEFAULT 'pessoal',
	ultima_mensagem TEXT NOT NULL DEFAULT ''
);
INSERT INTO agendamentos_v14 SELECT id, conversa, tipo, texto, opcoes, multipla, repeticao, dias, hora,
 data, ativo, proxima, ultima, ultimo_erro, previsto, conta, ultima_mensagem FROM agendamentos;
DROP TABLE agendamentos;
ALTER TABLE agendamentos_v14 RENAME TO agendamentos;
CREATE INDEX agendamentos_proxima ON agendamentos(ativo, proxima);
"#;

/// As ligações de voz. A linha da chamada fica em `mensagens` (`tipo` "chamada", com quem ligou e
/// quando); aqui ficam só a situação, a duração e a transcrição, ligadas pela chave da mensagem.
/// Apagar a linha da conversa apaga a chamada, e a transcrição vai junto.
const DDL_V15: &str = r#"
CREATE TABLE chamadas (
	conversa    TEXT NOT NULL,
	id          TEXT NOT NULL,
	situacao    TEXT NOT NULL CHECK (situacao IN ('atendida', 'perdida', 'recusada')),
	duracao     INTEGER NOT NULL DEFAULT 0,
	transcricao TEXT,
	UNIQUE (conversa, id)
);
CREATE UNIQUE INDEX chamadas_id ON chamadas(id);
CREATE TRIGGER chamadas_ad AFTER DELETE ON mensagens WHEN old.tipo = 'chamada' BEGIN
	DELETE FROM chamadas WHERE conversa = old.conversa AND id = old.id;
END;
"#;

/// v16: quantos membros o grupo tem além da conta (0 = não se sabe), para a mensagem minha só
/// ficar lida quando todos leram.
const DDL_V16: &str = r#"ALTER TABLE conversas ADD COLUMN membros INTEGER NOT NULL DEFAULT 0;"#;

/// v17: a ligação foi de vídeo.
const DDL_V17: &str = r#"ALTER TABLE chamadas ADD COLUMN video INTEGER NOT NULL DEFAULT 0;"#;

/// Cria ou atualiza o esquema conforme o `PRAGMA user_version`, numa transação só. Banco já na
/// versão atual (ou mais nova) não roda nada.
pub(crate) fn migrar(conexao: &Connection) -> Result<(), ErroHistorico> {
    let versao: i64 = conexao.query_row("PRAGMA user_version", [], |linha| linha.get(0))?;
    if versao >= VERSAO_ESQUEMA {
        return Ok(());
    }
    let transacao = conexao.unchecked_transaction()?;
    for (destino, ddl) in (1..).zip(MIGRACOES) {
        if versao < destino {
            transacao
                .execute_batch(ddl)
                .map_err(|fonte| ErroHistorico::Migracao {
                    versao: destino,
                    fonte,
                })?;
        }
    }
    transacao.execute_batch(&format!("PRAGMA user_version = {VERSAO_ESQUEMA}"))?;
    transacao.commit()?;
    Ok(())
}

#[cfg(test)]
mod tests {
    use std::path::{Path, PathBuf};

    use rusqlite::Connection;
    use tempfile::TempDir;

    use super::*;
    use crate::abertura::Historico;
    use crate::chave::Chave;

    const CHAVE: Chave = Chave::de_bytes([0x5a; 32]);

    /// Banco cifrado na versão `versao`, montado só com as DDL antigas, mais os dados.
    fn banco_antigo(ddls: &[&str], versao: i64, dados: &str) -> (TempDir, PathBuf) {
        let pasta = tempfile::tempdir().expect("pasta");
        let caminho = pasta.path().join("historico.db");
        let conexao = Connection::open(&caminho).expect("abrir");
        conexao.execute_batch(&CHAVE.pragma()).expect("chave");
        for ddl in ddls {
            conexao.execute_batch(ddl).expect(ddl);
        }
        conexao
            .execute_batch(&format!("PRAGMA user_version = {versao};"))
            .expect("versão");
        conexao.execute_batch(dados).expect(dados);
        (pasta, caminho)
    }

    fn primeira(db: &Historico, consulta: &str) -> Vec<String> {
        let r = db.consultar(consulta, 1).expect(consulta);
        r.linhas.into_iter().next().unwrap_or_default()
    }

    fn abrir(caminho: &Path) -> Historico {
        Historico::abrir(caminho, &CHAVE).expect("Abrir")
    }

    /// Banco v2, como os de produção antes da v3, migrado até a versão atual.
    #[test]
    fn migracao_v2_para_v3() {
        let (_pasta, caminho) = banco_antigo(
            &[DDL_V1, DDL_V2],
            2,
            "INSERT INTO conversas (jid, nome, tipo, ultima_em) VALUES ('g1@g.us', 'Família', 'grupo', 500);
             INSERT INTO mensagens (conversa, id, remetente, de_mim, em, tipo, texto) VALUES ('g1@g.us', 'A1', 'x@s.whatsapp.net', 0, 500, 'texto', 'viagem de férias');",
        );
        let db = abrir(&caminho);
        assert_eq!(primeira(&db, "PRAGMA user_version"), ["17"]);
        assert_eq!(
            primeira(
                &db,
                "SELECT lida_ate, arquivada, favorita, marcada_nao_lida, fixada_em IS NULL, silenciada_ate IS NULL
		FROM conversas WHERE jid = 'g1@g.us'"
            ),
            ["500", "0", "0", "0", "1", "1"],
            "estado inicial da conversa inesperado"
        );
        for consulta in [
            "SELECT estado, editada, apagada, bruto FROM mensagens",
            "SELECT conversa, mensagem_id, remetente, emoji, em FROM reacoes",
            "SELECT chave, valor FROM meta",
            "SELECT conversa, mensagem, participante, estado, em FROM recibos",
        ] {
            db.consultar(consulta, 1).expect(consulta);
        }
        let r = db
            .consultar("SELECT estado, editada, apagada FROM v_mensagens", 1)
            .expect("visão com colunas novas");
        assert_eq!(r.linhas.len(), 1);
        assert_eq!(
            primeira(
                &db,
                "SELECT count(*) FROM mensagens_fts WHERE mensagens_fts MATCH 'ferias'"
            ),
            ["1"],
            "FTS depois da migração"
        );
    }

    /// Agendamento de antes da v9 fica na conta pessoal.
    #[test]
    fn migracao_mantem_agendamento_pessoal() {
        let (_pasta, caminho) = banco_antigo(
            &[
                DDL_V1, DDL_V2, DDL_V3, DDL_V4, DDL_V5, DDL_V6, DDL_V7, DDL_V8,
            ],
            8,
            "INSERT INTO agendamentos (conversa,tipo,texto,repeticao) VALUES ('5511999999999@s.whatsapp.net','texto','Preservar','unico')",
        );
        let db = abrir(&caminho);
        let ag = db.agendamento_por_id(1).expect("agendamento");
        let dados = serde_json::to_value(&ag.agendamento).expect("json");
        assert_eq!(
            dados["conta"], "pessoal",
            "migração perdeu a conta pessoal: {dados}"
        );
        assert_eq!(
            ag.agendamento.texto, "Preservar",
            "migração perdeu o texto: {dados}"
        );
    }

    /// A v14 tira o nome do produto da fila: as tabelas e as metas `hermes_*` viram `agente_*`,
    /// o dono do pedido vira `gateway`, quem pediu vem da marca do grupo (ou da conversa direta),
    /// as identidades gravadas pelo plugin saem e o agendamento aceita qualquer conta.
    #[test]
    fn migracao_v14_renomeia_a_fila_do_agente() {
        let (_pasta, caminho) = banco_antigo(
            &MIGRACOES[..13],
            13,
            "INSERT INTO mensagens (conversa, id, remetente, de_mim, em, tipo, texto) VALUES
               ('5511900000001@s.whatsapp.net', 'D1', '5511900000001@s.whatsapp.net', 0, 100, 'texto', 'oi'),
               ('120363000000000001@g.us', 'G1', '5511900000002@s.whatsapp.net', 0, 110, 'texto', 'pedido'),
               ('120363000000000001@g.us', 'G2', '5511900000002@s.whatsapp.net', 0, 120, 'texto', 'sem marca');
             INSERT INTO hermes_entradas (seq, estado, dono, erro) VALUES
               (1, 'concluida', 'gw-1', ''), (2, 'pendente', '', ''), (3, 'pendente', '', '');
             INSERT INTO hermes_respostas (chave, resumo, estado, descricao) VALUES
               ('k1', 'r', 'enviada', 'aprovacao:  [Aprovação Hermes]');
             INSERT INTO meta (chave, valor) VALUES
               ('hermes_grupo_entrada:2', '5511900000002@s.whatsapp.net'),
               ('hermes_dono', '5511900000001@s.whatsapp.net'), ('hermes_grupo', '120363000000000001@g.us'),
               ('hermes_grupo_inicio', '0'), ('hermes_grupo_gateway', 'gw-1'), ('hermes_grupo_visto', '5'),
               ('agente_visto', '100'), ('agente_erro', 'falhou'),
               ('hermes_menu:M1', '{}'), ('hermes_escolha:E1', '{}');
             INSERT INTO agendamentos (conversa, tipo, texto, repeticao, conta) VALUES
               ('5511900000001@s.whatsapp.net', 'texto', 'Aviso', 'unico', 'agentes');",
        );
        let db = abrir(&caminho);
        assert_eq!(primeira(&db, "PRAGMA user_version"), ["17"]);
        let fila = db
            .consultar(
                "SELECT seq, estado, gateway, solicitante FROM agente_entradas ORDER BY seq",
                10,
            )
            .expect("fila");
        assert_eq!(
            fila.linhas,
            [
                ["1", "concluida", "gw-1", "5511900000001@s.whatsapp.net"],
                ["2", "pendente", "", "5511900000002@s.whatsapp.net"],
                ["3", "pendente", "", ""],
            ]
        );
        assert_eq!(
            primeira(&db, "SELECT chave, estado, descricao FROM agente_respostas"),
            ["k1", "enviada", "aprovacao:  [Aprovação]"]
        );
        assert_eq!(
            primeira(
                &db,
                "SELECT group_concat(chave, ' ') FROM (SELECT chave FROM meta WHERE chave LIKE 'hermes%' OR chave LIKE 'agente%' ORDER BY chave)"
            ),
            ["agente_erro agente_escolha:E1 agente_menu:M1 agente_visto"]
        );
        assert_eq!(
            primeira(
                &db,
                "SELECT group_concat(name, ' ') FROM (SELECT name FROM sqlite_master WHERE name LIKE 'hermes%' OR name LIKE 'agente%' OR name LIKE 'agendamentos%' ORDER BY name)"
            ),
            ["agendamentos agendamentos_proxima agente_entradas agente_pendentes agente_respostas"]
        );
        assert_eq!(
            primeira(
                &db,
                "SELECT instr(sql, 'CHECK') FROM sqlite_master WHERE name = 'agendamentos'"
            ),
            ["0"],
            "o agendamento ainda restringe a conta"
        );
        let ag = db.agendamento_por_id(1).expect("agendamento");
        assert_eq!(ag.agendamento.conta, "agentes");
        assert_eq!(ag.agendamento.texto, "Aviso");
    }

    /// v15: a tabela das chamadas, vazia, sem mexer nas mensagens que já existem.
    #[test]
    fn registro_chamada_migracao_v15_cria_a_tabela() {
        let (_pasta, caminho) = banco_antigo(
            &MIGRACOES[..14],
            14,
            "INSERT INTO mensagens (conversa, id, remetente, de_mim, em, tipo, texto) VALUES
               ('5511900000001@s.whatsapp.net', 'D1', '5511900000001@s.whatsapp.net', 0, 100, 'texto', 'oi');",
        );
        let db = abrir(&caminho);
        assert_eq!(primeira(&db, "PRAGMA user_version"), ["17"]);
        assert_eq!(primeira(&db, "SELECT count(*) FROM chamadas"), ["0"]);
        assert_eq!(
            primeira(&db, "SELECT id, texto FROM mensagens"),
            ["D1", "oi"]
        );
    }

    /// v17: as chamadas que já existiam ficam de voz.
    #[test]
    fn registro_chamada_migracao_v17_marca_as_antigas_como_voz() {
        let (_pasta, caminho) = banco_antigo(
            &MIGRACOES[..16],
            16,
            "INSERT INTO chamadas (conversa, id, situacao, duracao) VALUES
               ('5511900000001@s.whatsapp.net', 'C1', 'atendida', 30);",
        );
        let db = abrir(&caminho);
        assert_eq!(primeira(&db, "PRAGMA user_version"), ["17"]);
        assert_eq!(
            primeira(&db, "SELECT id, situacao, duracao, video FROM chamadas"),
            ["C1", "atendida", "30", "0"]
        );
    }
}
