//! Erro das operações do histórico.

use std::io;
use std::path::PathBuf;

use thiserror::Error;

use zap_regras::contas::ErroContas;

/// Falha ao abrir, migrar, gravar ou consultar o histórico.
#[derive(Debug, Error)]
pub enum ErroHistorico {
    /// O arquivo do histórico não existe (só na abertura para leitura, que não cria o banco).
    #[error("histórico não encontrado em {}: {fonte}", caminho.display())]
    Ausente {
        caminho: PathBuf,
        #[source]
        fonte: io::Error,
    },
    /// Abertura para escrita de um banco ainda em claro: a conversão para cifrado é só do
    /// `zap serve`.
    #[error(
        "o histórico em {} ainda está em claro (banco de uma versão anterior): só o `zap serve` \
         converte para cifrado; para só ler, abra em modo leitura",
        .0.display()
    )]
    EmClaro(PathBuf),
    /// O SQLite ligado não é o SQLCipher (`PRAGMA cipher_version` vazio): gravar seria em claro.
    #[error(
        "o SQLite ligado não tem SQLCipher (PRAGMA cipher_version vazio); o histórico não abre em claro"
    )]
    SemSqlcipher,
    /// Uma migração do esquema falhou; nada da transação fica gravado.
    #[error("migrando o esquema do histórico para v{versao}: {fonte}")]
    Migracao {
        versao: i64,
        #[source]
        fonte: rusqlite::Error,
    },
    /// A consulta não achou o registro pedido.
    #[error("registro não encontrado no histórico")]
    NaoEncontrado,
    /// Pedido do agente ou menu que não existe, não está autorizado ou já foi tomado.
    #[error("pedido indisponível, não autorizado ou já assumido")]
    Conflito,
    /// Estado de conclusão do agente fora de `concluida`, `falha` e `incerto`.
    #[error("estado do pedido do agente inválido")]
    EstadoAgenteInvalido,
    /// A mesma chave de resposta do agente veio com outro conteúdo.
    #[error("identidade de resposta reutilizada com outro conteúdo")]
    RespostaReutilizada,
    /// Origem de envio fora de `aviso`, `agendamento` e `manual`.
    #[error("origem de envio inválida")]
    OrigemEnvioInvalida,
    /// Tipo de envio fora de texto, enquete, imagem, vídeo, áudio e documento.
    #[error("tipo de envio inválido")]
    TipoEnvioInvalido,
    /// Estado de recibo fora de `entregue`, `lida` e `tocada`.
    #[error("estado de recibo desconhecido: {0:?}")]
    EstadoReciboDesconhecido(String),
    /// O arquivo da chave dá acesso a grupo ou a outros usuários.
    #[error(
        "a chave do histórico em {} tem permissão {modo:04o}; deixe só o dono ler (chmod 600)",
        caminho.display()
    )]
    ChaveExposta { caminho: PathBuf, modo: u32 },
    /// O arquivo da chave não existe, mas o banco cifrado com ela existe: uma chave nova não o
    /// abriria.
    #[error(
        "a chave do histórico sumiu de {}, e o banco cifrado em {} só abre com ela; recupere o \
         arquivo da chave (não é gerada outra)",
        chave.display(),
        banco.display()
    )]
    ChaveAusente { chave: PathBuf, banco: PathBuf },
    /// O arquivo da chave não tem 64 dígitos hexadecimais (o conteúdo não aparece no erro).
    #[error("o arquivo da chave do histórico em {} não contém uma chave válida", .0.display())]
    ChaveInvalida(PathBuf),
    /// O sistema não forneceu bytes aleatórios para gerar a chave.
    #[error("sem fonte de aleatoriedade para gerar a chave do histórico: {0}")]
    Aleatoriedade(getrandom::Error),
    /// O SQLCipher recusou a instrução com a chave; o detalhe do SQLite fica de fora porque
    /// traria o texto da instrução, com a chave.
    #[error("o SQLCipher recusou a chave do histórico")]
    ChaveRecusada,
    /// Outro processo tem o banco em claro aberto: a conversão precisa dele sozinho.
    #[error(
        "o histórico em {} está aberto por outro programa (outro zap, a CLI ou o tray); feche-o \
         antes da conversão para cifrado",
        .0.display()
    )]
    ConversaoEmUso(PathBuf),
    /// A cópia cifrada não tem as mesmas linhas do original; o original fica como estava.
    #[error(
        "a cópia cifrada do histórico diverge na tabela {tabela} ({original} linhas no original, \
         {cifrada} na cópia); o original não foi trocado"
    )]
    ConversaoDivergente {
        tabela: String,
        original: i64,
        cifrada: i64,
    },
    /// A cópia cifrada não passou na conferência de integridade; o original fica como estava.
    #[error("a cópia cifrada do histórico falhou na conferência de integridade: {0}")]
    ConversaoCorrompida(String),
    /// Já existe uma cópia do original de outra conversão: não é sobrescrita.
    #[error(
        "já existe {}, cópia de um histórico anterior; mova-a para outro lugar antes da conversão",
        .0.display()
    )]
    CopiaExistente(PathBuf),
    /// Falha do SQLite (inclusive "file is not a database" com a chave errada).
    #[error(transparent)]
    Sqlite(rusqlite::Error),
    /// Falha de arquivo (permissão do banco, cabeçalho).
    #[error(transparent)]
    Io(#[from] io::Error),
    /// JSON gravado no banco que não decodifica.
    #[error("JSON inválido no histórico: {0}")]
    Json(#[from] serde_json::Error),
    /// Configuração da automação fora das regras das contas.
    #[error(transparent)]
    Contas(#[from] ErroContas),
    /// Falha de calendário ao calcular o dia de hoje.
    #[error(transparent)]
    Tempo(#[from] jiff::Error),
}

impl From<rusqlite::Error> for ErroHistorico {
    fn from(erro: rusqlite::Error) -> Self {
        match erro {
            rusqlite::Error::QueryReturnedNoRows => Self::NaoEncontrado,
            outro => Self::Sqlite(outro),
        }
    }
}

impl ErroHistorico {
    /// Se outra tentativa pode dar certo: banco ocupado ou travado, ou falha de E/S do SQLite ou
    /// do arquivo. Erro de dado (restrição, consulta inválida, registro ausente) repete igual.
    pub fn transitorio(&self) -> bool {
        match self {
            Self::Io(_) => true,
            Self::Sqlite(erro) => matches!(
                erro.sqlite_error_code(),
                Some(
                    rusqlite::ErrorCode::DatabaseBusy
                        | rusqlite::ErrorCode::DatabaseLocked
                        | rusqlite::ErrorCode::SystemIoFailure
                )
            ),
            _ => false,
        }
    }
}

#[cfg(test)]
mod tests {
    use rusqlite::ffi;

    use super::*;

    fn sqlite(codigo: i32) -> ErroHistorico {
        ErroHistorico::Sqlite(rusqlite::Error::SqliteFailure(
            ffi::Error::new(codigo),
            None,
        ))
    }

    #[test]
    fn banco_ocupado_travado_ou_com_falha_de_disco_e_transitorio() {
        for codigo in [
            ffi::SQLITE_BUSY,
            ffi::SQLITE_LOCKED,
            ffi::SQLITE_IOERR_WRITE,
        ] {
            assert!(sqlite(codigo).transitorio(), "código {codigo}");
        }
        assert!(ErroHistorico::Io(io::Error::other("disco")).transitorio());
    }

    #[test]
    fn erro_de_dado_nao_e_transitorio() {
        assert!(!sqlite(ffi::SQLITE_CONSTRAINT).transitorio());
        assert!(!ErroHistorico::NaoEncontrado.transitorio());
    }
}
