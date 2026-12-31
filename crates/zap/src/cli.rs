//! O despacho da CLI: o comando é o primeiro argumento, cada comando lê as próprias flags com o
//! clap, e a falha sai como `erro: <motivo>` com código 1.
//!
//! Códigos de saída: 0 no sucesso e na ajuda, 1 na falha do comando, 2 sem comando, com comando
//! desconhecido e com flag inválida em `serve`, `pair`, `send`, `sql`, `tray` e `abrir`. Nos
//! outros (`avisar`, `agentes`, `historico`), o erro da flag sai como falha do comando, com 1.

use std::io::{self, Read, Write};
use std::path::PathBuf;

use clap::Parser;
use clap::error::ErrorKind;
use thiserror::Error;

use zap_historico::ErroHistorico;
use zap_motor::ErroInicio;
use zap_regras::contas::ErroContas;
use zap_regras::destino::ErroDestino;
use zap_servico::{Encerramento, ErroAcao, ErroConfiguracao, ErroServico, ErroSocket};
use zap_sock::{ErroArquivoConta, ErroSock};

use crate::ajuda;
use crate::socket::Socket;
use crate::texto::ErroTexto;
use crate::{atualizar, contas, envio, historico, janela, pareamento, qr, servico, servicos, sql};

/// O que um comando usa do processo: a entrada e as saídas padrão, as variáveis de ambiente, o
/// socket das contas e o caminho do próprio executável. Os testes trocam tudo.
pub(crate) struct Contexto<'a> {
    pub(crate) entrada: &'a mut dyn Read,
    pub(crate) saida: &'a mut dyn Write,
    pub(crate) erro: &'a mut dyn Write,
    pub(crate) ambiente: &'a dyn Fn(&str) -> Option<String>,
    pub(crate) socket: &'a dyn Socket,
    /// `systemctl --user` com os argumentos; a falha é o texto dele.
    pub(crate) systemctl: &'a dyn Fn(&[&str]) -> Result<(), String>,
    pub(crate) executavel: Option<PathBuf>,
}

/// Falha de um comando; o texto vai depois de `erro: `.
#[derive(Debug, Error)]
pub(crate) enum ErroCli {
    /// Uso errado ou recusa, com o texto da mensagem.
    #[error("{0}")]
    Mensagem(String),
    /// A mensagem já saiu (ajuda ou erro de flag do clap): só falta o código de saída.
    #[error("saída {0}")]
    Sair(i32),
    #[error(transparent)]
    Historico(#[from] ErroHistorico),
    #[error(transparent)]
    Sock(#[from] ErroSock),
    #[error(transparent)]
    Contas(#[from] ErroContas),
    #[error(transparent)]
    ArquivoConta(#[from] ErroArquivoConta),
    #[error(transparent)]
    Destino(#[from] ErroDestino),
    #[error(transparent)]
    Texto(#[from] ErroTexto),
    #[error(transparent)]
    Socket(#[from] ErroSocket),
    #[error(transparent)]
    Inicio(#[from] ErroInicio),
    #[error(transparent)]
    Acao(#[from] ErroAcao),
    #[error(transparent)]
    Encerramento(#[from] Encerramento),
    #[error(transparent)]
    Servico(#[from] ErroServico),
    #[error(transparent)]
    Configuracao(#[from] ErroConfiguracao),
    #[error(transparent)]
    Json(#[from] serde_json::Error),
    #[error(transparent)]
    Io(#[from] io::Error),
}

/// Como um comando trata a flag inválida.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ErroDeFlag {
    /// Mostra o erro do clap e sai com 2.
    Sair,
    /// Devolve o erro como falha do comando, com 1.
    Devolver,
}

/// Roda a CLI com `argumentos` (o primeiro é o nome do programa) e devolve o código de saída.
pub(crate) fn executar(argumentos: &[String], ctx: &mut Contexto<'_>) -> i32 {
    let Some(comando) = argumentos.get(1) else {
        // A falha de escrita na saída de erro não tem para onde ir.
        let _ = ctx.erro.write_all(ajuda::texto().as_bytes());
        return 2;
    };
    let resto = &argumentos[2..];
    let resultado = match comando.as_str() {
        "serve" => servico::comando(resto, ctx),
        "pair" => pareamento::comando(resto, ctx),
        "qr" => qr::comando(resto, ctx),
        "send" => envio::send(resto, ctx),
        "avisar" => envio::avisar(resto, ctx),
        "agentes" => envio::agentes(resto, ctx),
        "historico" => historico::comando(resto, ctx),
        "sql" => sql::comando(resto, ctx),
        "tray" => janela::tray(resto, ctx),
        "abrir" => janela::abrir(resto, ctx),
        "contas" => contas::comando(resto, ctx),
        "atualizar" => atualizar::comando(resto, ctx),
        "servicos" => servicos::comando(resto, ctx),
        "help" | "-h" | "--help" => ctx
            .saida
            .write_all(ajuda::texto().as_bytes())
            .map_err(ErroCli::from),
        "version" | "-V" | "--version" => writeln!(
            ctx.saida,
            "zap {} (api {})",
            env!("CARGO_PKG_VERSION"),
            zap_api::VERSAO_API
        )
        .map_err(ErroCli::from),
        desconhecido => {
            let _ = write!(
                ctx.erro,
                "comando desconhecido: {desconhecido}\n\n{}",
                ajuda::texto()
            );
            return 2;
        }
    };
    match resultado {
        Ok(()) => 0,
        Err(ErroCli::Sair(codigo)) => codigo,
        Err(erro) => {
            let _ = writeln!(ctx.erro, "erro: {erro}");
            1
        }
    }
}

/// Lê as flags do comando `nome` com o parser `T`.
///
/// # Errors
///
/// [`ErroCli::Sair`] com 0 depois da ajuda do comando e com 2 depois do erro de flag em
/// [`ErroDeFlag::Sair`]; [`ErroCli::Mensagem`] com o erro de flag em [`ErroDeFlag::Devolver`].
pub(crate) fn analisar<T: Parser>(
    nome: &str,
    argumentos: &[String],
    modo: ErroDeFlag,
    ctx: &mut Contexto<'_>,
) -> Result<T, ErroCli> {
    let todos = std::iter::once(format!("zap {nome}")).chain(argumentos.iter().cloned());
    let erro = match T::try_parse_from(todos) {
        Ok(lidos) => return Ok(lidos),
        Err(erro) => erro,
    };
    if matches!(
        erro.kind(),
        ErrorKind::DisplayHelp | ErrorKind::DisplayVersion
    ) {
        write!(ctx.saida, "{}", erro.render())?;
        return Err(ErroCli::Sair(0));
    }
    match modo {
        ErroDeFlag::Sair => {
            write!(ctx.erro, "{}", erro.render())?;
            Err(ErroCli::Sair(2))
        }
        ErroDeFlag::Devolver => {
            let texto = erro.render().to_string();
            let primeira = texto.lines().next().unwrap_or_default();
            Err(ErroCli::Mensagem(
                primeira
                    .strip_prefix("error: ")
                    .unwrap_or(primeira)
                    .to_owned(),
            ))
        }
    }
}

/// Valor booleano de flag (`--x=false`): `1`, `t`, `true` e as grafias em maiúsculas são
/// verdadeiro; `0`, `f`, `false` e as grafias em maiúsculas são falso.
///
/// # Errors
///
/// `parse error: "<valor>"` para valor fora da lista.
pub(crate) fn bool_go(valor: &str) -> Result<bool, String> {
    match valor {
        "1" | "t" | "T" | "TRUE" | "true" | "True" => Ok(true),
        "0" | "f" | "F" | "FALSE" | "false" | "False" => Ok(false),
        outro => Err(format!("parse error: {outro:?}")),
    }
}

/// A pasta de dados: a da flag `--data` ou a padrão do XDG.
pub(crate) fn pasta_de(data: Option<PathBuf>, ctx: &Contexto<'_>) -> PathBuf {
    data.unwrap_or_else(|| crate::pastas::pasta_dados(ctx.ambiente))
}

#[cfg(test)]
mod tests {
    use crate::ajuda::TEXTO_AJUDA;
    use crate::testes::{SocketFalso, rodar};

    #[test]
    fn sem_comando_mostra_a_ajuda_na_saida_de_erro_com_codigo_2() {
        let r = rodar(&[], "", &[], &SocketFalso::default());
        assert_eq!((r.codigo, r.saida.as_str()), (2, ""));
        assert_eq!(r.erro, TEXTO_AJUDA);
    }

    #[test]
    fn comando_desconhecido_sai_com_2() {
        let r = rodar(&["voar"], "", &[], &SocketFalso::default());
        assert_eq!(r.codigo, 2);
        assert_eq!(
            r.erro,
            format!("comando desconhecido: voar\n\n{}", TEXTO_AJUDA)
        );
    }

    #[test]
    fn help_vai_para_a_saida_padrao_com_codigo_0() {
        for pedido in ["help", "-h", "--help"] {
            let r = rodar(&[pedido], "", &[], &SocketFalso::default());
            assert_eq!((r.codigo, r.erro.as_str()), (0, ""), "{pedido}");
            assert_eq!(r.saida, TEXTO_AJUDA, "{pedido}");
        }
    }

    #[test]
    fn ajuda_sem_as_flags_descartadas_e_com_os_varios_comandos_do_sql() {
        for descartada in ["--navegador", "--perfil-separado", "--web", "47430"] {
            assert!(!TEXTO_AJUDA.contains(descartada), "{descartada}");
        }
        assert!(TEXTO_AJUDA.contains("Vários comandos (a; b): vale o resultado do último."));
        for comando in [
            "zap serve",
            "zap pair",
            "zap send",
            "zap avisar",
            "zap agentes",
            "zap historico",
            "zap sql",
            "zap tray",
            "zap abrir",
        ] {
            assert!(TEXTO_AJUDA.contains(comando), "{comando}");
        }
    }

    #[test]
    fn falha_do_comando_sai_com_erro_e_codigo_1() {
        let r = rodar(
            &["send", "--data", "/tmp"],
            "oi",
            &[],
            &SocketFalso::default(),
        );
        assert_eq!((r.codigo, r.erro.as_str()), (1, "erro: informe --to\n"));
    }

    #[test]
    fn flag_invalida_sai_com_2_nos_comandos_exit_on_error_e_1_nos_outros() {
        let r = rodar(&["send", "--voar"], "", &[], &SocketFalso::default());
        assert_eq!(r.codigo, 2, "{r:?}");
        assert!(r.erro.contains("--voar"), "{r:?}");
        let r = rodar(&["avisar", "--voar"], "", &[], &SocketFalso::default());
        assert_eq!(r.codigo, 1, "{r:?}");
        assert!(
            r.erro.starts_with("erro: ") && r.erro.contains("--voar"),
            "{r:?}"
        );
    }

    #[test]
    fn versao_vai_para_a_saida_padrao_com_codigo_0() {
        for pedido in ["version", "-V", "--version"] {
            let r = rodar(&[pedido], "", &[], &SocketFalso::default());
            assert_eq!(
                (r.codigo, r.saida, r.erro.as_str()),
                (
                    0,
                    format!("zap {} (api 2)\n", env!("CARGO_PKG_VERSION")),
                    ""
                ),
                "{pedido}"
            );
        }
    }

    #[test]
    fn ajuda_do_comando_sai_com_0() {
        let r = rodar(&["sql", "--help"], "", &[], &SocketFalso::default());
        assert_eq!(r.codigo, 0, "{r:?}");
        assert!(r.saida.contains("--limite"), "{r:?}");
    }

    #[test]
    fn booleano_aceita_o_formato_do_go() {
        assert_eq!(super::bool_go("false"), Ok(false));
        assert_eq!(super::bool_go("T"), Ok(true));
        assert!(super::bool_go("sim").is_err());
    }
}
