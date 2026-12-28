//! `zap atualizar`: procura uma versão nova do zap na página de releases e instala pelo
//! `instalar.sh` dela.
//!
//! Com `--sozinho` (o que o `zap-atualizar.timer` roda a cada minuto), a versão nova entra assim que
//! é publicada, e uma notificação conta depois. Com `--avisar`, ela só vira uma notificação com o
//! botão "Atualizar", e nada muda até o clique. A instalação reinicia os serviços, então a ligação
//! em andamento adia a atualização.

use std::path::{Path, PathBuf};
use std::process::Command;
use std::time::Duration;

use clap::Parser;

use zap_api::StatusConexao;
use zap_sock::{Cliente, listar_contas};

use crate::cli::{Contexto, ErroCli, ErroDeFlag, analisar};
use crate::pastas::{caminhos, caminhos_conta, pasta_dados};

/// O repositório dos releases.
const REPO: &str = "WSjunior/zap";
/// A versão que está rodando.
const VERSAO: &str = env!("CARGO_PKG_VERSION");
/// Quanto a notificação espera o clique.
const ESPERA_CLIQUE: Duration = Duration::from_mins(50);
/// O arquivo, na pasta de dados, com a versão que o `--sozinho` não conseguiu instalar.
const ARQUIVO_FALHA: &str = "atualizacao-falhou";
/// Quanto o `--sozinho` espera para tentar de novo a versão que falhou.
const ESPERA_FALHA: Duration = Duration::from_hours(6);
/// Quanto cada serviço tem para dizer se está numa ligação.
const PRAZO_STATUS: Duration = Duration::from_secs(5);

use self::avisos::Avisos;

/// `zap atualizar`: instala a versão nova do release, se houver.
#[derive(Debug, Parser)]
struct ArgsAtualizar {
    /// Só avisa da versão nova, com o botão que instala.
    #[arg(long, conflicts_with = "sozinho")]
    avisar: bool,
    /// Instala sem perguntar e avisa depois; numa ligação, deixa para a próxima procura.
    #[arg(long)]
    sozinho: bool,
}

/// O comando `zap atualizar [--avisar]`.
///
/// # Errors
///
/// [`ErroCli::Mensagem`] quando o release não responde, a instalação falha ou, sem `--avisar`,
/// uma conta está numa ligação.
pub(crate) fn comando(argumentos: &[String], ctx: &mut Contexto<'_>) -> Result<(), ErroCli> {
    let args: ArgsAtualizar = analisar("atualizar", argumentos, ErroDeFlag::Sair, ctx)?;
    let Some(tag) = versao_nova(VERSAO, &ultima_versao()?) else {
        if !args.avisar && !args.sozinho {
            writeln!(ctx.saida, "zap {VERSAO} é a versão mais nova")?;
        }
        return Ok(());
    };
    let prefixo = ctx
        .executavel
        .as_deref()
        .and_then(prefixo)
        .ok_or_else(|| ErroCli::Mensagem("não sei onde o zap está instalado".to_owned()))?
        .to_owned();
    let raiz = pasta_dados(ctx.ambiente);
    let sockets = sockets(&raiz);
    if args.avisar {
        return tokio::runtime::Builder::new_current_thread()
            .enable_all()
            .build()?
            .block_on(avisar(&tag, &prefixo, &sockets));
    }
    if args.sozinho {
        if em_ligacao(&sockets).is_some() || falhou_ha_pouco(&raiz.join(ARQUIVO_FALHA), &tag) {
            return Ok(());
        }
        // Uma instalação por vez: a procura seguinte começa antes de um download lento acabar.
        let trava = std::fs::File::create(raiz.join("atualizar.lock"))?;
        if trava.try_lock().is_err() {
            return Ok(());
        }
        let resultado = instalar(&tag, &prefixo);
        if resultado.is_err() {
            std::fs::write(raiz.join(ARQUIVO_FALHA), &tag)?;
        }
        contar(&tag, &resultado)?;
        return resultado;
    }
    if let Some(conta) = em_ligacao(&sockets) {
        return Err(ErroCli::Mensagem(format!(
            "a conta {conta} está numa ligação; atualize quando ela acabar"
        )));
    }
    instalar(&tag, &prefixo)?;
    writeln!(ctx.saida, "zap atualizado para {tag}")?;
    Ok(())
}

/// A notificação com o botão "Atualizar" e, no clique, a instalação. A ligação em andamento
/// troca o texto da notificação e espera outro clique.
async fn avisar(tag: &str, prefixo: &Path, sockets: &[(String, PathBuf)]) -> Result<(), ErroCli> {
    let avisos = Avisos::conectar().await?;
    let titulo = format!("zap {tag} disponível");
    let mut corpo = format!("Você está na v{VERSAO}. Atualizar reinicia o zap.");
    loop {
        if !avisos.perguntar(&titulo, &corpo).await? {
            return Ok(());
        }
        if let Some(conta) = em_ligacao(sockets) {
            corpo = format!("A conta {conta} está numa ligação: atualize quando ela acabar.");
            continue;
        }
        let resultado = instalar(tag, prefixo);
        let (titulo, corpo) = desfecho(tag, &resultado);
        avisos.informar(&titulo, &corpo).await?;
        return resultado;
    }
}

/// O título e o corpo da notificação que conta como a instalação terminou.
fn desfecho(tag: &str, resultado: &Result<(), ErroCli>) -> (String, String) {
    match resultado {
        Ok(()) => (format!("zap atualizado para {tag}"), String::new()),
        Err(erro) => ("A atualização do zap falhou".to_owned(), erro.to_string()),
    }
}

/// Conta numa notificação como a instalação terminou. Servidor sem desktop não tem onde mostrar: o
/// registro do serviço já guarda a falha.
fn contar(tag: &str, resultado: &Result<(), ErroCli>) -> Result<(), ErroCli> {
    let (titulo, corpo) = desfecho(tag, resultado);
    let avisado: Result<(), ErroCli> = tokio::runtime::Builder::new_current_thread()
        .enable_all()
        .build()?
        .block_on(async { Avisos::conectar().await?.informar(&titulo, &corpo).await });
    if let Err(erro) = avisado {
        log::info!("{titulo} (sem notificação: {erro})");
    }
    Ok(())
}

/// Se a instalação da `tag` falhou há menos de [`ESPERA_FALHA`]: sem isso, a procura de minuto em
/// minuto baixaria o pacote de novo a cada uma.
fn falhou_ha_pouco(arquivo: &Path, tag: &str) -> bool {
    let recente = || {
        let idade = arquivo.metadata().ok()?.modified().ok()?.elapsed().ok()?;
        Some(idade < ESPERA_FALHA)
    };
    std::fs::read_to_string(arquivo).is_ok_and(|falhou| falhou == tag) && recente() == Some(true)
}

/// A tag da versão nova em `url` (o endereço final de `releases/latest`, que termina em
/// `/tag/v<versão>`), quando ela é maior que `atual`.
fn versao_nova(atual: &str, url: &str) -> Option<String> {
    let tag = url.rsplit_once("/tag/")?.1;
    let nova = numeros(tag.strip_prefix('v')?)?;
    (nova > numeros(atual)?).then(|| tag.to_owned())
}

/// "1.2.3" em números, para comparar 0.10 depois de 0.9.
fn numeros(versao: &str) -> Option<Vec<u64>> {
    versao.split('.').map(|n| n.parse().ok()).collect()
}

/// O `PREFIX` da instalação: a pasta acima da `bin` do executável.
fn prefixo(executavel: &Path) -> Option<&Path> {
    let bin = executavel.parent()?;
    (bin.file_name()? == "bin").then(|| bin.parent()).flatten()
}

/// O endereço final de `releases/latest`, que o GitHub manda para a tag da última versão.
fn ultima_versao() -> Result<String, ErroCli> {
    // O Windows 10 em diante traz o `curl.exe`.
    let nulo = if cfg!(windows) { "NUL" } else { "/dev/null" };
    let saida = Command::new("curl")
        .args(["-fsSIL", "-o", nulo, "-w", "%{url_effective}"])
        .arg(format!("https://github.com/{REPO}/releases/latest"))
        .output()?;
    if !saida.status.success() {
        return Err(ErroCli::Mensagem(format!(
            "a página de releases não respondeu: {}",
            String::from_utf8_lossy(&saida.stderr).trim()
        )));
    }
    Ok(String::from_utf8_lossy(&saida.stdout).into_owned())
}

/// Roda o `instalar.sh` da `tag` no `prefixo`: ele baixa o pacote, confere o checksum, copia e
/// reinicia os serviços.
#[cfg(not(windows))]
fn instalar(tag: &str, prefixo: &Path) -> Result<(), ErroCli> {
    let script = format!("https://raw.githubusercontent.com/{REPO}/{tag}/instalar.sh");
    let status = Command::new("bash")
        .args([
            "-c",
            "set -o pipefail; curl -fsSL \"$1\" | bash",
            "zap-atualizar",
        ])
        .arg(script)
        .env("PREFIX", prefixo)
        .status()?;
    if status.success() {
        Ok(())
    } else {
        Err(ErroCli::Mensagem(format!(
            "o instalar.sh saiu com {status}"
        )))
    }
}

/// No Windows, o `instalar.ps1` da `tag`, pelo PowerShell: ele encerra o zap, troca os
/// arquivos e sobe os serviços de novo.
#[cfg(windows)]
fn instalar(tag: &str, prefixo: &Path) -> Result<(), ErroCli> {
    let script = format!("https://raw.githubusercontent.com/{REPO}/{tag}/instalar.ps1");
    let status = Command::new("powershell")
        .args([
            "-NoProfile",
            "-ExecutionPolicy",
            "Bypass",
            "-Command",
            "irm $env:ZAP_INSTALADOR | iex",
        ])
        .env("ZAP_INSTALADOR", script)
        .env("PREFIX", prefixo)
        .status()?;
    if status.success() {
        Ok(())
    } else {
        Err(ErroCli::Mensagem(format!(
            "o instalar.ps1 saiu com {status}"
        )))
    }
}

/// O socket de cada conta: a pessoal e as do `zap contas`.
fn sockets(raiz: &Path) -> Vec<(String, PathBuf)> {
    let mut sockets = vec![("pessoal".to_owned(), caminhos(raiz.to_owned()).socket)];
    for nome in listar_contas(raiz).unwrap_or_default() {
        if let Ok(caminhos) = caminhos_conta(raiz, &nome) {
            sockets.push((nome, caminhos.socket));
        }
    }
    sockets
}

/// A primeira conta numa ligação; o serviço parado não está.
fn em_ligacao(sockets: &[(String, PathBuf)]) -> Option<String> {
    sockets.iter().find_map(|(nome, socket)| {
        Cliente::new(socket)
            .com_prazo(PRAZO_STATUS)
            .obter::<StatusConexao>("/status")
            .ok()
            .and_then(|status| status.chamada)
            .map(|_| nome.clone())
    })
}

/// As notificações do desktop pela sessão do D-Bus.
#[cfg(not(windows))]
mod avisos {
    use std::collections::HashMap;

    use futures_util::StreamExt;
    use zbus::zvariant::Value;

    use super::ESPERA_CLIQUE;
    use crate::cli::ErroCli;

    const SERVICO_AVISOS: &str = "org.freedesktop.Notifications";
    const CAMINHO_AVISOS: &str = "/org/freedesktop/Notifications";
    /// A chave do botão "Atualizar".
    const ACAO_ATUALIZAR: &str = "atualizar";

    fn erro_avisos(erro: zbus::Error) -> ErroCli {
        ErroCli::Mensagem(format!("notificações do desktop: {erro}"))
    }

    /// As notificações do desktop pela sessão do D-Bus.
    pub(super) struct Avisos {
        proxy: zbus::Proxy<'static>,
    }

    impl Avisos {
        pub(super) async fn conectar() -> Result<Self, ErroCli> {
            Self::conectar_dbus().await.map_err(erro_avisos)
        }

        /// Mostra a notificação com o botão "Atualizar" e espera: `true` no clique, `false` quando
        /// ela sai sem clique ou o tempo de espera acaba.
        pub(super) async fn perguntar(&self, titulo: &str, corpo: &str) -> Result<bool, ErroCli> {
            self.perguntar_dbus(titulo, corpo)
                .await
                .map_err(erro_avisos)
        }

        /// Mostra uma notificação sem botão.
        pub(super) async fn informar(&self, titulo: &str, corpo: &str) -> Result<(), ErroCli> {
            self.notificar(titulo, corpo, &[], -1)
                .await
                .map(drop)
                .map_err(erro_avisos)
        }

        async fn conectar_dbus() -> zbus::Result<Self> {
            let conexao = zbus::Connection::session().await?;
            let proxy =
                zbus::Proxy::new(&conexao, SERVICO_AVISOS, CAMINHO_AVISOS, SERVICO_AVISOS).await?;
            Ok(Self { proxy })
        }

        async fn perguntar_dbus(&self, titulo: &str, corpo: &str) -> zbus::Result<bool> {
            // Ouvidos antes do `Notify`: o clique não chega antes da escuta.
            let mut invocadas = self.proxy.receive_signal("ActionInvoked").await?;
            let mut fechadas = self.proxy.receive_signal("NotificationClosed").await?;
            let id = self
                .notificar(titulo, corpo, &[ACAO_ATUALIZAR, "Atualizar"], 0)
                .await?;
            let espera = async {
                loop {
                    tokio::select! {
                        Some(sinal) = invocadas.next() => {
                            if let Ok((de, chave)) = sinal.body().deserialize::<(u32, String)>()
                                && de == id && chave == ACAO_ATUALIZAR
                            {
                                return true;
                            }
                        }
                        Some(sinal) = fechadas.next() => {
                            if let Ok((de, _motivo)) = sinal.body().deserialize::<(u32, u32)>()
                                && de == id
                            {
                                return false;
                            }
                        }
                        else => return false,
                    }
                }
            };
            let clicou = tokio::time::timeout(ESPERA_CLIQUE, espera)
                .await
                .unwrap_or(false);
            // Some com o clique ou o fim da espera; a que já saiu não tem o que fechar.
            let _ = self
                .proxy
                .call::<_, _, ()>("CloseNotification", &(id,))
                .await;
            Ok(clicou)
        }

        async fn notificar(
            &self,
            titulo: &str,
            corpo: &str,
            acoes: &[&str],
            prazo: i32,
        ) -> zbus::Result<u32> {
            let dicas = HashMap::from([("desktop-entry", Value::from("zap"))]);
            self.proxy
                .call(
                    "Notify",
                    &(
                        "zap",
                        0_u32,
                        "zappessoal",
                        titulo,
                        corpo,
                        acoes,
                        dicas,
                        prazo,
                    ),
                )
                .await
        }
    }
}

/// As notificações do Windows (toast), pelas do ícone da bandeja.
#[cfg(windows)]
mod avisos {
    use super::ESPERA_CLIQUE;
    use crate::cli::ErroCli;

    fn erro_avisos(erro: impl std::fmt::Display) -> ErroCli {
        ErroCli::Mensagem(format!("notificações do Windows: {erro}"))
    }

    /// O toast do Windows não precisa de conexão: a struct só segura o lugar da do D-Bus.
    pub(super) struct Avisos;

    impl Avisos {
        pub(super) async fn conectar() -> Result<Self, ErroCli> {
            Ok(Self)
        }

        /// Mostra o toast com o botão "Atualizar" e espera: `true` no clique.
        pub(super) async fn perguntar(&self, titulo: &str, corpo: &str) -> Result<bool, ErroCli> {
            let (titulo, corpo) = (titulo.to_owned(), corpo.to_owned());
            tokio::task::spawn_blocking(move || {
                zap_tray::perguntar_atualizacao(&titulo, &corpo, ESPERA_CLIQUE)
            })
            .await
            .map_err(erro_avisos)?
            .map_err(erro_avisos)
        }

        /// Mostra um toast sem botão.
        pub(super) async fn informar(&self, titulo: &str, corpo: &str) -> Result<(), ErroCli> {
            let (titulo, corpo) = (titulo.to_owned(), corpo.to_owned());
            tokio::task::spawn_blocking(move || zap_tray::informar(&titulo, &corpo))
                .await
                .map_err(erro_avisos)?
                .map_err(erro_avisos)
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ULTIMA: &str = "https://github.com/dono/zap/releases/tag/v0.3.0";

    #[test]
    fn versao_nova_so_quando_a_do_release_e_maior() {
        assert_eq!(versao_nova("0.2.0", ULTIMA).as_deref(), Some("v0.3.0"));
        assert_eq!(versao_nova("0.2.9", ULTIMA).as_deref(), Some("v0.3.0"));
        assert_eq!(versao_nova("0.3.0", ULTIMA), None, "a mesma");
        assert_eq!(versao_nova("0.10.0", ULTIMA), None, "compilada mais nova");
        assert_eq!(
            versao_nova("0.2.0", "https://github.com/dono/zap/releases/tag/v0.10.1").as_deref(),
            Some("v0.10.1"),
            "número, não texto"
        );
    }

    #[test]
    fn versao_nova_ignora_endereco_sem_tag() {
        assert_eq!(
            versao_nova("0.2.0", "https://github.com/dono/zap/releases"),
            None
        );
        assert_eq!(
            versao_nova("0.2.0", "https://github.com/dono/zap/releases/tag/ultima"),
            None
        );
        assert_eq!(versao_nova("0.2.0", ""), None);
    }

    #[test]
    fn so_a_versao_que_falhou_espera_para_tentar_de_novo() {
        let pasta = tempfile::tempdir().expect("pasta");
        let arquivo = pasta.path().join(ARQUIVO_FALHA);
        assert!(!falhou_ha_pouco(&arquivo, "v0.3.0"), "nenhuma falhou");
        std::fs::write(&arquivo, "v0.3.0").expect("marca");
        assert!(falhou_ha_pouco(&arquivo, "v0.3.0"));
        assert!(
            !falhou_ha_pouco(&arquivo, "v0.3.1"),
            "a seguinte entra logo"
        );
    }

    #[test]
    fn prefixo_e_a_pasta_acima_da_bin() {
        assert_eq!(
            prefixo(Path::new("/opt/zap/bin/zap")),
            Some(Path::new("/opt/zap"))
        );
        assert_eq!(prefixo(Path::new("/opt/zap/target/release/zap")), None);
    }
}
