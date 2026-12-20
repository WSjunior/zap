//! `zap tray` e `zap abrir`: o ícone da bandeja e a janela do `zap-cliente`. Sem navegador: a
//! janela é sempre a do cliente nativo.

use std::ffi::OsString;
use std::fs;
use std::path::{Path, PathBuf};

use clap::Parser;

use zap_historico::Chave;
use zap_servico::Configuracao;
use zap_tray::{ICONE_BASE, Opcoes};

use crate::cli::{Contexto, ErroCli, ErroDeFlag, analisar, bool_go, pasta_de};
use crate::pastas::{caminho_chave, caminho_configuracao, caminhos, caminhos_conta};

/// O nome do cliente nativo (`crates/zap-cliente/`).
const BINARIO_CLIENTE: &str = "zap-cliente";

/// `zap tray`: ícone na bandeja com o contador de não lidas, as notificações e a janela.
#[derive(Debug, Parser)]
struct ArgsTray {
    /// Pasta de dados.
    #[arg(long, allow_hyphen_values = true)]
    data: Option<PathBuf>,
    /// Cliente nativo: auto (zap-cliente ao lado do zap ou no PATH) ou o caminho do binário.
    #[arg(long, default_value = "auto", allow_hyphen_values = true)]
    cliente: String,
}

/// `zap abrir`: abre a janela da conta ou a traz para a frente.
#[derive(Debug, Parser)]
struct ArgsAbrir {
    /// Conta da janela; cada conta tem a sua.
    #[arg(long, default_value = "pessoal", allow_hyphen_values = true)]
    conta: String,
    /// Pasta de dados.
    #[arg(long, allow_hyphen_values = true)]
    data: Option<PathBuf>,
    /// Cliente nativo: auto (zap-cliente ao lado do zap ou no PATH) ou o caminho do binário.
    #[arg(long, default_value = "auto", allow_hyphen_values = true)]
    cliente: String,
    /// Não sobe o serviço zap-tray.
    #[arg(long = "sem-tray", num_args = 0..=1, require_equals = true,
          default_missing_value = "true", default_value = "false", value_parser = bool_go)]
    sem_tray: bool,
}

/// `zap tray`: o ícone da bandeja da conta pessoal, até "Sair do ícone".
///
/// # Errors
///
/// Falha ao gravar o ícone das notificações, ao ler a chave ou ao pôr o ícone na bandeja.
pub(crate) fn tray(argumentos: &[String], ctx: &mut Contexto<'_>) -> Result<(), ErroCli> {
    let args: ArgsTray = analisar("tray", argumentos, ErroDeFlag::Sair, ctx)?;
    let config = Configuracao::ler(&caminho_configuracao(args.data.as_deref(), ctx.ambiente))?;
    let chave_em = caminho_chave(args.data.as_deref(), ctx.ambiente);
    let conta = caminhos(pasta_de(args.data, ctx));
    // No Windows não há systemd para impedir a segunda bandeja: a trava faz isso.
    #[cfg(windows)]
    let Some(_trava) = crate::servicos::travar_bandeja(&conta.pasta)? else {
        return Ok(());
    };
    let cliente = cliente_de(&args.cliente, ctx);
    // O servidor de notificações precisa de um arquivo para o ícone.
    let icone = conta.pasta.join("icone.png");
    fs::write(&icone, ICONE_BASE)?;
    let chave = Chave::carregar_ou_criar(&chave_em, &conta.historico)?;
    zap_tray::rodar(Opcoes {
        socket: conta.socket,
        historico: conta.historico,
        chave,
        cliente,
        icone_notificacao: icone,
        fuso: config.fuso,
    })
    .map_err(|erro| ErroCli::Mensagem(erro.to_string()))
}

/// `zap abrir`: abre a janela do cliente (ou a traz para frente), como o clique no ícone. É o
/// comando do atalho no menu de aplicativos, por isso também sobe o serviço do tray quando ele foi
/// fechado: sem ele não há contador nem notificações.
///
/// # Errors
///
/// Sem o cliente nativo, ou quando ele não parte ou a janela não vem para frente.
pub(crate) fn abrir(argumentos: &[String], ctx: &mut Contexto<'_>) -> Result<(), ErroCli> {
    let args: ArgsAbrir = analisar("abrir", argumentos, ErroDeFlag::Sair, ctx)?;
    let conta = caminhos_conta(&pasta_de(args.data, ctx), &args.conta)?;
    if !args.sem_tray {
        // Sem efeito se o tray já estiver rodando; a falha (unit ausente) não impede a janela.
        subir_tray(ctx);
    }
    let cliente = cliente_de(&args.cliente, ctx);
    zap_tray::abrir_janela(cliente, conta.socket)
        .map_err(|erro| ErroCli::Mensagem(erro.to_string()))
}

/// `systemctl --user start zap-tray.service`, registrando a falha no log.
fn subir_tray(ctx: &Contexto<'_>) {
    if let Err(erro) = (ctx.systemctl)(&["start", "zap-tray.service"]) {
        log::warn!("não foi possível subir o zap-tray: {erro}");
    }
}

/// O cliente do `--cliente`, com a procura ao lado do executável e no `PATH` do contexto.
fn cliente_de(valor: &str, ctx: &Contexto<'_>) -> Option<PathBuf> {
    let path = (ctx.ambiente)("PATH").map(OsString::from);
    resolver_cliente(
        valor,
        ctx.executavel.as_deref(),
        |caminho| caminho.is_file(),
        |nome| zap_tray::procurar_no_path(nome, path.clone()),
    )
}

/// O cliente nativo da janela: `auto` procura ao lado do executável do zap e depois no `PATH`;
/// vazio fica sem cliente; outro valor é o caminho do binário.
fn resolver_cliente(
    valor: &str,
    executavel: Option<&Path>,
    existe: impl Fn(&Path) -> bool,
    procurar: impl Fn(&str) -> Option<PathBuf>,
) -> Option<PathBuf> {
    match valor {
        "auto" => executavel
            .and_then(Path::parent)
            .map(|pasta| pasta.join(format!("{BINARIO_CLIENTE}{}", std::env::consts::EXE_SUFFIX)))
            .filter(|ao_lado| existe(ao_lado))
            .or_else(|| procurar(BINARIO_CLIENTE)),
        "" => None,
        caminho => Some(PathBuf::from(caminho)),
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    /// O cliente nativo é achado ao lado do executável do zap ou no `PATH`.
    #[test]
    fn cliente_nativo_ao_lado_do_zap_ou_no_path() {
        let exe = Some(Path::new("/opt/zap/zap"));
        let ao_lado = |p: &Path| p == Path::new("/opt/zap/zap-cliente");
        let nenhum = |_: &Path| false;
        let no_path = |_: &str| Some(PathBuf::from("/usr/bin/zap-cliente"));
        let sem_path = |_: &str| None;

        assert_eq!(
            resolver_cliente("auto", exe, ao_lado, no_path),
            Some(PathBuf::from("/opt/zap/zap-cliente")),
            "ao lado do zap vence o PATH"
        );
        assert_eq!(
            resolver_cliente("auto", exe, nenhum, no_path),
            Some(PathBuf::from("/usr/bin/zap-cliente")),
            "sem binário ao lado, usa o do PATH"
        );
        assert_eq!(resolver_cliente("auto", exe, nenhum, sem_path), None);
        assert_eq!(
            resolver_cliente("", exe, ao_lado, no_path),
            None,
            "--cliente= vazio fica sem cliente"
        );
        assert_eq!(
            resolver_cliente("/x/meu-cliente", exe, nenhum, sem_path),
            Some(PathBuf::from("/x/meu-cliente")),
            "caminho explícito vale como veio"
        );
    }
}
