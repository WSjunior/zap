//! Apoio dos testes: banco cifrado temporário e leitura de uma linha em texto.

use std::path::{Path, PathBuf};

use tempfile::TempDir;

use zap_api::Contato;
use zap_historico::{Chave, Conversa, Historico, Mensagem};
use zap_regras::agente::Politica;

/// Chave fixa dos testes.
pub(crate) const CHAVE: Chave = Chave::de_bytes([0x5a; 32]);

/// O dono fictício da conta de agente.
pub(crate) const DONO: &str = "5511900000001@s.whatsapp.net";

/// O remetente fictício dos menus interativos.
pub(crate) const BOT_INTERACAO: &str = "5511900000002@s.whatsapp.net";

/// O grupo autorizado fictício.
pub(crate) const GRUPO: &str = "120363000000000001@g.us";

/// A política de uma conta de agente com o [`DONO`], mais `autorizados` e `grupos`.
pub(crate) fn politica(autorizados: &[&str], grupos: &[&str]) -> Politica {
    let lista = |l: &[&str]| l.iter().map(|j| (*j).to_owned()).collect::<Vec<_>>();
    Politica::nova(DONO, &lista(autorizados), &lista(grupos)).expect("política")
}

/// Banco aberto para escrita numa pasta temporária, que some com ele.
pub(crate) struct Banco {
    pub(crate) db: Historico,
    pub(crate) caminho: PathBuf,
    pub(crate) _pasta: TempDir,
}

/// `historico.db` novo, cifrado, numa pasta temporária.
pub(crate) fn abrir_teste() -> Banco {
    let pasta = tempfile::tempdir().expect("pasta temporária");
    let caminho = pasta.path().join("historico.db");
    let db = Historico::abrir(&caminho, &CHAVE).expect("abrir");
    Banco {
        db,
        caminho,
        _pasta: pasta,
    }
}

/// A primeira linha da consulta, em texto (vazia quando não há linha).
pub(crate) fn linha(db: &Historico, consulta: &str) -> Vec<String> {
    let resultado = db.consultar(consulta, 1).expect(consulta);
    resultado.linhas.into_iter().next().unwrap_or_default()
}

/// Texto no grupo `g1@g.us`, de um telefone, em 1700000000.
pub(crate) fn msg(id: &str, texto: &str) -> Mensagem {
    Mensagem {
        conversa: "g1@g.us".to_owned(),
        id: id.to_owned(),
        remetente: "5562999990000@s.whatsapp.net".to_owned(),
        em: 1_700_000_000,
        tipo: "texto".to_owned(),
        texto: texto.to_owned(),
        ..Mensagem::default()
    }
}

/// Mensagem com os campos mais usados nos testes.
pub(crate) fn mensagem(
    conversa: &str,
    id: &str,
    remetente: &str,
    em: i64,
    tipo: &str,
    texto: &str,
) -> Mensagem {
    Mensagem {
        conversa: conversa.to_owned(),
        id: id.to_owned(),
        remetente: remetente.to_owned(),
        em,
        tipo: tipo.to_owned(),
        texto: texto.to_owned(),
        ..Mensagem::default()
    }
}

/// Grava e falha o teste se der erro.
pub(crate) fn salvar(db: &Historico, m: &Mensagem) {
    db.salvar_mensagem(m).expect("salvar mensagem");
}

/// Conversa com JID, nome, tipo e número.
pub(crate) fn conversa(jid: &str, nome: &str, tipo: &str, numero: &str) -> Conversa {
    Conversa {
        jid: jid.to_owned(),
        nome: nome.to_owned(),
        tipo: tipo.to_owned(),
        numero: numero.to_owned(),
    }
}

/// Contato com JID, número e nome.
pub(crate) fn contato(jid: &str, numero: &str, nome: &str) -> Contato {
    Contato {
        jid: jid.to_owned(),
        numero: numero.to_owned(),
        nome: nome.to_owned(),
        ..Default::default()
    }
}

/// Executa SQL direto no banco cifrado por uma segunda conexão, para gravar registros no formato
/// das versões anteriores.
pub(crate) fn executar_sql(caminho: &Path, sql: &str) {
    let conexao = rusqlite::Connection::open(caminho).expect("segunda conexão");
    conexao
        .execute_batch(&format!("PRAGMA key = \"x'{}'\";", CHAVE.hex()))
        .expect("chave");
    conexao.execute_batch(sql).expect(sql);
}
