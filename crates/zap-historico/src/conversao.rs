//! Conversão do `historico.db` em claro de versões anteriores para o SQLCipher, feita uma vez pelo
//! `zap serve` antes da primeira abertura para escrita.
//!
//! Segue o roteiro do ZapFast: o original continua valendo até a cópia cifrada estar pronta e
//! conferida, e só então um `rename` atômico a põe no lugar. Uma queda no meio deixa o original
//! como estava e, no máximo, a cópia parcial, descartada na tentativa seguinte.

use std::fs::{self, OpenOptions};
use std::io;
#[cfg(unix)]
use std::os::unix::fs::{MetadataExt, OpenOptionsExt, PermissionsExt};
use std::path::{Path, PathBuf};
use std::time::Duration;

use rusqlite::{Connection, ErrorCode, OpenFlags, params};

use crate::abertura::{aplicar_chave, em_claro, pasta_de, sincronizar_pasta};
use crate::chave::Chave;
use crate::erro::ErroHistorico;

/// Sufixo da cópia cifrada enquanto é montada.
const SUFIXO_CIFRANDO: &str = ".cifrando";

/// Sufixo do original em claro guardado depois da conversão (R3 do plano).
const SUFIXO_PRE_RUST: &str = ".pre-rust";

/// A marca de app state já ressincronizado: a sessão nova do Rust precisa ressincronizar.
const MARCA_APPSTATE: &str = "appstate_ressincronizado";

/// Converte para cifrado o histórico em claro de versões anteriores; devolve `true` quando
/// converteu.
///
/// Arquivo ausente ou já cifrado fica como está (`false`). No em claro:
/// - o original é travado com exclusividade (`locking_mode = EXCLUSIVE` no `main`) do export
///   até depois do `rename`; o `PRAGMA journal_mode = DELETE` incorpora e apaga o `-wal` e o
///   `-shm`; com outro processo (outro zap, a CLI, o tray) no banco, a conversão é recusada na
///   hora;
/// - `ATTACH … KEY` e `sqlcipher_export` montam a cópia cifrada em `historico.db.cifrando`
///   (0600), com o `user_version` e o `application_id`, que o export não copia;
/// - a cópia é conferida contra o original (os mesmos objetos no `sqlite_master`, a mesma
///   contagem de linhas por tabela e o `integrity-check` do FTS5) e, aberta sozinha com a
///   chave, pelo `PRAGMA integrity_check`;
/// - a marca `appstate_ressincronizado` sai da cópia;
/// - o original fica em `historico.db.pre-rust` (0600) e a cópia toma o lugar dele por
///   `rename`.
///
/// # Errors
///
/// [`ErroHistorico::ConversaoEmUso`] com o banco aberto por outro processo,
/// [`ErroHistorico::ConversaoDivergente`] e [`ErroHistorico::ConversaoCorrompida`] quando a
/// cópia não confere, [`ErroHistorico::CopiaExistente`] quando já há um `pre-rust` de outro
/// banco, [`ErroHistorico::Sqlite`] e [`ErroHistorico::Io`] nas demais falhas. Em todos os
/// casos o original fica intacto.
pub fn converter_se_em_claro(caminho: &Path, chave: &Chave) -> Result<bool, ErroHistorico> {
    converter_com(caminho, chave, &|| Ok(()))
}

/// A conversão, com `antes_de_trocar` chamado logo antes do `rename` (a costura dos testes de
/// interrupção e de concorrência).
fn converter_com(
    caminho: &Path,
    chave: &Chave,
    antes_de_trocar: &dyn Fn() -> io::Result<()>,
) -> Result<bool, ErroHistorico> {
    if !em_claro(caminho)? {
        return Ok(false);
    }
    let pre_rust = com_sufixo(caminho, SUFIXO_PRE_RUST);
    if pre_rust.exists() && !mesmo_arquivo(caminho, &pre_rust)? {
        return Err(ErroHistorico::CopiaExistente(pre_rust));
    }
    // A trava exclusiva vale do export até depois do rename: ninguém lê, grava nem volta o
    // banco para WAL enquanto a cópia é montada, conferida e posta no lugar.
    let original = travar(caminho)?;
    let cifrando = Descartavel::novo(com_sufixo(caminho, SUFIXO_CIFRANDO))?;
    exportar(&original, &cifrando.caminho, chave)?;
    conferir_integridade(&cifrando.caminho, chave)?;
    OpenOptions::new()
        .write(true)
        .open(&cifrando.caminho)?
        .sync_all()?;

    let guardado = guardar_original(caminho, &pre_rust)?;
    antes_de_trocar()?;
    fs::rename(&cifrando.caminho, caminho)?;
    cifrando.entregue();
    if let Some(guardado) = guardado {
        guardado.entregue();
    }
    sincronizar_pasta(&pasta_de(caminho))?;
    // O original (agora só o `pre-rust`) não foi alterado por esta conexão; fechá-la solta a
    // trava.
    drop(original);
    Ok(true)
}

/// Abre o original e o trava com exclusividade até a conexão fechar.
///
/// `locking_mode = EXCLUSIVE` só no `main`: a trava obtida não é solta no fim da transação, e a
/// cópia anexada depois continua no modo normal (a conferência a abre noutra conexão). O
/// `journal_mode = DELETE` incorpora e apaga o `-wal` e o `-shm`; o `BEGIN EXCLUSIVE` garante a
/// trava mesmo quando o banco já estava em DELETE. Com outro processo no banco, qualquer passo
/// devolve "database is locked" na hora: a espera de trava desta conexão é zero (o rusqlite
/// abre com 5 s).
fn travar(caminho: &Path) -> Result<Connection, ErroHistorico> {
    let em_uso = || ErroHistorico::ConversaoEmUso(caminho.to_path_buf());
    let ocupado = |erro: rusqlite::Error| match erro.sqlite_error_code() {
        Some(ErrorCode::DatabaseBusy | ErrorCode::DatabaseLocked) => em_uso(),
        _ => erro.into(),
    };
    let original = Connection::open_with_flags(
        caminho,
        OpenFlags::SQLITE_OPEN_READ_WRITE | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    original.busy_timeout(Duration::ZERO)?;
    original
        .query_row("PRAGMA main.locking_mode = EXCLUSIVE", [], |_| Ok(()))
        .map_err(ocupado)?;
    let modo = original
        .query_row("PRAGMA main.journal_mode = DELETE", [], |l| {
            l.get::<_, String>(0)
        })
        .map_err(ocupado)?;
    if !modo.eq_ignore_ascii_case("delete") {
        return Err(em_uso());
    }
    original
        .execute_batch("BEGIN EXCLUSIVE; COMMIT;")
        .map_err(ocupado)?;
    if ["-wal", "-shm"]
        .iter()
        .any(|sufixo| com_sufixo(caminho, sufixo).exists())
    {
        return Err(em_uso());
    }
    original.execute_batch("PRAGMA temp_store = MEMORY;")?;
    Ok(original)
}

/// Monta a cópia cifrada em `destino` pela conexão travada e a confere contra o original.
fn exportar(original: &Connection, destino: &Path, chave: &Chave) -> Result<(), ErroHistorico> {
    let anexar = || {
        // A chave vai como parâmetro: o texto da instrução, que um erro do rusqlite mostraria,
        // não a leva.
        original.execute(
            "ATTACH DATABASE ?1 AS cifrado KEY ?2",
            params![texto_do_caminho(destino)?, format!("x'{}'", chave.hex())],
        )?;
        Ok::<_, ErroHistorico>(())
    };
    anexar()?;
    original.query_row("SELECT sqlcipher_export('cifrado')", [], |_| Ok(()))?;
    for pragma in ["user_version", "application_id"] {
        let valor: i64 = original.pragma_query_value(None, pragma, |l| l.get(0))?;
        original.pragma_update(Some("cifrado"), pragma, valor)?;
    }
    // O `sqlcipher_export` grava as tabelas virtuais (o FTS) direto no `sqlite_master` da cópia,
    // e esta conexão não as enxerga até anexar de novo.
    original.execute_batch("DETACH DATABASE cifrado;")?;
    anexar()?;
    let conferida = conferir_anexada(original);
    let marca = conferida.and_then(|()| {
        original.execute(
            "DELETE FROM cifrado.meta WHERE chave = ?1",
            [MARCA_APPSTATE],
        )?;
        Ok(())
    });
    original.execute_batch("DETACH DATABASE cifrado;")?;
    marca
}

/// Abre a cópia sozinha, com a chave, e roda o `PRAGMA integrity_check`.
fn conferir_integridade(destino: &Path, chave: &Chave) -> Result<(), ErroHistorico> {
    let copia = Connection::open_with_flags(
        destino,
        OpenFlags::SQLITE_OPEN_READ_ONLY | OpenFlags::SQLITE_OPEN_NO_MUTEX,
    )?;
    aplicar_chave(&copia, chave)?;
    let resultado: String = copia.query_row("PRAGMA integrity_check", [], |l| l.get(0))?;
    if resultado != "ok" {
        return Err(ErroHistorico::ConversaoCorrompida(resultado));
    }
    Ok(())
}

/// Confere a cópia anexada como `cifrado` contra o original no `main`:
/// - os mesmos objetos (tipo e nome) no `sqlite_master`;
/// - a mesma contagem de linhas em cada tabela;
/// - o `integrity-check` de cada índice FTS5 da cópia, com o `rank` 1, que também compara o
///   índice com a tabela de conteúdo (`mensagens`).
fn conferir_anexada(conexao: &Connection) -> Result<(), ErroHistorico> {
    let objetos = |banco: &str| -> rusqlite::Result<Vec<(String, String, String)>> {
        conexao
            .prepare(&format!(
                "SELECT type, name, COALESCE(sql, '') FROM {banco}.sqlite_master ORDER BY type, name"
            ))?
            .query_map([], |l| Ok((l.get(0)?, l.get(1)?, l.get(2)?)))?
            .collect()
    };
    let (no_original, na_copia) = (objetos("main")?, objetos("cifrado")?);
    let nomes = |lista: &[(String, String, String)]| -> Vec<String> {
        lista.iter().map(|(t, n, _)| format!("{t} {n}")).collect()
    };
    let (esperados, copiados) = (nomes(&no_original), nomes(&na_copia));
    if esperados != copiados {
        let faltam: Vec<&str> = esperados
            .iter()
            .filter(|n| !copiados.contains(n))
            .map(String::as_str)
            .collect();
        let sobram: Vec<&str> = copiados
            .iter()
            .filter(|n| !esperados.contains(n))
            .map(String::as_str)
            .collect();
        return Err(ErroHistorico::ConversaoCorrompida(format!(
            "o esquema da cópia diverge do original (faltam: {}; sobram: {})",
            faltam.join(", "),
            sobram.join(", ")
        )));
    }

    for (tipo, tabela, sql) in &no_original {
        if tipo != "table" || tabela.starts_with("sqlite_") {
            continue;
        }
        let nome = tabela.replace('"', "\"\"");
        let contar = |banco: &str| {
            conexao.query_row(
                &format!("SELECT count(*) FROM {banco}.\"{nome}\""),
                [],
                |l| l.get::<_, i64>(0),
            )
        };
        let (original, cifrada) = (contar("main")?, contar("cifrado")?);
        if original != cifrada {
            return Err(ErroHistorico::ConversaoDivergente {
                tabela: tabela.clone(),
                original,
                cifrada,
            });
        }
        if sql.to_ascii_lowercase().contains("using fts5") {
            conexao
                .execute(
                    &format!(
                        "INSERT INTO cifrado.\"{nome}\"(\"{nome}\", rank) \
                         VALUES ('integrity-check', 1)"
                    ),
                    [],
                )
                .map_err(|erro| {
                    ErroHistorico::ConversaoCorrompida(format!(
                        "o índice de busca {tabela} da cópia não confere: {erro}"
                    ))
                })?;
        }
    }
    Ok(())
}

/// O caminho como texto, que o `ATTACH` pede.
fn texto_do_caminho(caminho: &Path) -> io::Result<&str> {
    caminho.to_str().ok_or_else(|| {
        io::Error::new(
            io::ErrorKind::InvalidInput,
            "o caminho do histórico não é UTF-8",
        )
    })
}

/// Os dois nomes apontam para o mesmo arquivo.
/// No Windows a conversão não acontece (não há histórico em claro de antes), e a resposta é
/// sempre não: a cópia que já existe é recusada.
fn mesmo_arquivo(a: &Path, b: &Path) -> io::Result<bool> {
    let (a, b) = (fs::metadata(a)?, fs::metadata(b)?);
    #[cfg(unix)]
    return Ok((a.dev(), a.ino()) == (b.dev(), b.ino()));
    #[cfg(windows)]
    {
        let _ = (a, b);
        Ok(false)
    }
}

/// Guarda o original como `pre-rust` (um segundo nome para o mesmo arquivo, sem cópia), só
/// para o dono. Devolve o nome criado agora, para ser desfeito se a troca não acontecer; um
/// `pre-rust` que já é o próprio original (tentativa anterior interrompida) é reaproveitado.
fn guardar_original(caminho: &Path, pre_rust: &Path) -> Result<Option<Descartavel>, ErroHistorico> {
    let criado = match fs::hard_link(caminho, pre_rust) {
        Ok(()) => Some(Descartavel {
            caminho: pre_rust.to_path_buf(),
            manter: false,
        }),
        Err(erro) if erro.kind() == io::ErrorKind::AlreadyExists => {
            if !mesmo_arquivo(caminho, pre_rust)? {
                return Err(ErroHistorico::CopiaExistente(pre_rust.to_path_buf()));
            }
            None
        }
        Err(erro) => return Err(erro.into()),
    };
    #[cfg(unix)]
    fs::set_permissions(pre_rust, fs::Permissions::from_mode(0o600))?;
    Ok(criado)
}

/// Arquivo da conversão apagado no fim, a não ser que [`Descartavel::entregue`] o libere.
struct Descartavel {
    caminho: PathBuf,
    manter: bool,
}

impl Descartavel {
    /// Arquivo novo e vazio, com 0600 (a sobra de uma tentativa anterior vai embora).
    fn novo(caminho: PathBuf) -> io::Result<Self> {
        match fs::remove_file(&caminho) {
            Err(erro) if erro.kind() != io::ErrorKind::NotFound => return Err(erro),
            _ => {}
        }
        let mut opcoes = OpenOptions::new();
        opcoes.write(true).create_new(true);
        #[cfg(unix)]
        opcoes.mode(0o600);
        opcoes.open(&caminho)?;
        Ok(Self {
            caminho,
            manter: false,
        })
    }

    /// O arquivo fica.
    fn entregue(mut self) {
        self.manter = true;
    }
}

impl Drop for Descartavel {
    fn drop(&mut self) {
        if self.manter {
            return;
        }
        // Sem como relatar daqui: a sobra da cópia é apagada na tentativa seguinte, e o
        // `pre-rust` que sobrar é o próprio original, reaproveitado.
        let _ = fs::remove_file(&self.caminho);
    }
}

/// `historico.db` + sufixo, na mesma pasta.
fn com_sufixo(caminho: &Path, sufixo: &str) -> PathBuf {
    let mut nome = caminho.as_os_str().to_os_string();
    nome.push(sufixo);
    PathBuf::from(nome)
}

#[cfg(test)]
mod tests {
    use std::fs;

    use rusqlite::Connection;

    use super::*;

    const BANCO_EM_CLARO: &str = concat!(
        env!("CARGO_MANIFEST_DIR"),
        "/tests/fixtures/historico-v12-claro.db"
    );

    /// Conexão com o original no `main` e a cópia anexada como `cifrado`, as duas em memória e
    /// montadas pelo mesmo SQL.
    fn par_em_memoria(sql: &str) -> Connection {
        let conexao = Connection::open_in_memory().expect("conexão");
        conexao
            .execute_batch("ATTACH DATABASE ':memory:' AS cifrado;")
            .expect("anexar");
        for banco in ["main", "cifrado"] {
            conexao
                .execute_batch(&sql.replace("{banco}", banco))
                .expect(sql);
        }
        conexao
    }

    #[test]
    fn converter_recusa_copia_sem_um_objeto_do_esquema() {
        let conexao =
            par_em_memoria("CREATE TABLE {banco}.t (a); INSERT INTO {banco}.t VALUES (1);");
        conexao
            .execute_batch("CREATE INDEX main.t_a ON t (a);")
            .expect("índice só no original");
        let erro = conferir_anexada(&conexao).expect_err("aceitou a cópia sem o índice");
        assert!(
            matches!(erro, ErroHistorico::ConversaoCorrompida(_)),
            "{erro:?}"
        );
        assert!(erro.to_string().contains("t_a"), "{erro}");
    }

    #[test]
    fn converter_recusa_copia_com_indice_de_busca_inconsistente() {
        // Conteúdo gravado sem passar pelo índice: o `integrity-check` do FTS5 acusa.
        let conexao = par_em_memoria(
            "CREATE TABLE {banco}.mensagens (seq INTEGER PRIMARY KEY, texto TEXT);
             CREATE VIRTUAL TABLE {banco}.mensagens_fts USING fts5(
                 texto, content = 'mensagens', content_rowid = 'seq');
             INSERT INTO {banco}.mensagens VALUES (1, 'sem índice');",
        );
        let erro = conferir_anexada(&conexao).expect_err("aceitou o índice inconsistente");
        assert!(
            matches!(erro, ErroHistorico::ConversaoCorrompida(_)),
            "{erro:?}"
        );
        assert!(erro.to_string().contains("mensagens_fts"), "{erro}");
    }

    #[test]
    fn converter_trava_o_original_ate_o_rename() {
        let pasta = tempfile::tempdir().expect("pasta");
        let caminho = pasta.path().join("historico.db");
        fs::copy(BANCO_EM_CLARO, &caminho).expect("cópia");
        let chave = Chave::de_bytes([0x5a; 32]);
        let tentativas = std::cell::RefCell::new(Vec::new());

        // Outro processo (outro zap chamado pelo Hermes) chega logo antes do rename.
        converter_com(&caminho, &chave, &|| {
            let intruso = Connection::open(&caminho).map_err(io::Error::other)?;
            intruso
                .busy_timeout(std::time::Duration::ZERO)
                .map_err(io::Error::other)?;
            let mut registro = tentativas.borrow_mut();
            registro.push(
                intruso
                    .query_row("PRAGMA journal_mode = WAL", [], |l| l.get::<_, String>(0))
                    .map(|modo| format!("modo {modo}"))
                    .map_err(|e| e.sqlite_error_code()),
            );
            registro.push(
                intruso
                    .execute(
                        "INSERT INTO meta (chave, valor) VALUES ('intrusa', '1')",
                        [],
                    )
                    .map(|n| format!("{n} linha gravada"))
                    .map_err(|e| e.sqlite_error_code()),
            );
            registro.push(
                intruso
                    .query_row("SELECT count(*) FROM meta", [], |l| l.get::<_, i64>(0))
                    .map(|n| format!("{n} lidas"))
                    .map_err(|e| e.sqlite_error_code()),
            );
            Ok(())
        })
        .expect("converter");

        let ocupado = Err(Some(rusqlite::ErrorCode::DatabaseBusy));
        assert_eq!(
            *tentativas.borrow(),
            [ocupado.clone(), ocupado.clone(), ocupado],
            "o intruso usou o original durante a conversão"
        );
        let mut sobra: Vec<_> = fs::read_dir(pasta.path())
            .expect("listar")
            .map(|e| {
                e.expect("entrada")
                    .file_name()
                    .to_string_lossy()
                    .into_owned()
            })
            .collect();
        sobra.sort();
        assert_eq!(sobra, ["historico.db", "historico.db.pre-rust"]);
        // Nada se perdeu e nada entrou: o cifrado e o original guardado seguem válidos.
        let cifrado = Connection::open(&caminho).expect("cifrado");
        aplicar_chave(&cifrado, &chave).expect("chave");
        let meta = |c: &Connection| {
            c.query_row("SELECT count(*) FROM meta", [], |l| l.get::<_, i64>(0))
                .expect("meta")
        };
        assert_eq!(meta(&cifrado), 9);
        let original =
            Connection::open(pasta.path().join("historico.db.pre-rust")).expect("pre-rust");
        assert_eq!(meta(&original), 10);
    }

    #[test]
    fn converter_interrompido_antes_do_rename_deixa_o_original_intacto() {
        let pasta = tempfile::tempdir().expect("pasta");
        let caminho = pasta.path().join("historico.db");
        fs::copy(BANCO_EM_CLARO, &caminho).expect("cópia");
        let antes = fs::read(&caminho).expect("arquivo");
        let chave = Chave::de_bytes([0x5a; 32]);
        let chamado = std::cell::Cell::new(false);

        let erro = converter_com(&caminho, &chave, &|| {
            chamado.set(true);
            Err(io::Error::other("queda simulada antes do rename"))
        })
        .expect_err("a queda não interrompeu a conversão");

        assert!(chamado.get(), "a conversão não chegou ao rename");
        assert!(erro.to_string().contains("queda simulada"), "{erro}");
        assert_eq!(fs::read(&caminho).expect("arquivo"), antes);
        let sobra: Vec<_> = fs::read_dir(pasta.path())
            .expect("listar")
            .map(|e| e.expect("entrada").file_name())
            .collect();
        assert_eq!(sobra, ["historico.db"], "sobrou arquivo da conversão");
        // O original segue legível em claro.
        let conexao = Connection::open(&caminho).expect("abrir original");
        let mensagens: i64 = conexao
            .query_row("SELECT count(*) FROM mensagens", [], |l| l.get(0))
            .expect("ler original");
        assert_eq!(mensagens, 20);
        drop(conexao);

        // A conversão seguinte, sem queda, completa normalmente.
        assert!(converter_se_em_claro(&caminho, &chave).expect("converter"));
    }
}
