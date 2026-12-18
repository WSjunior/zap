//! Os serviços no Windows, onde não há systemd: o `zapw servicos`, que sobe com a sessão (pela
//! chave `Run` do registro que o instalador grava), liga o `zap serve` de cada conta sem janela,
//! religa o que cair, sobe a bandeja e procura versão nova uma vez por dia.
//!
//! Os comandos que no Linux chamam `systemctl --user` (criar, remover e reiniciar conta, subir a
//! bandeja) passam por [`controlar`], que traduz a unit para o vigia:
//!
//! | Pedido | No Windows |
//! |---|---|
//! | `enable --now zap@<conta>.service` | tira a marca de desligada e garante o vigia, que liga o serviço em até [`INTERVALO_VIGIA`] |
//! | `disable --now zap@<conta>.service` | marca a conta como desligada e encerra o serviço dela |
//! | `restart zap@<conta>.service` | encerra o serviço; o vigia o liga de novo |
//! | `start zap-tray.service` | sobe a bandeja, se ela não estiver rodando |
//!
//! Cada serviço grava o PID no `zap.pid` da pasta da conta e o log no `zap.log` dela. Para parar,
//! o `zap.parar` na pasta pede o encerramento ordenado (o mesmo do SIGTERM no Linux: a ligação em
//! andamento fica no histórico e a sessão se desconecta); só o serviço que não sai a tempo é
//! encerrado à força. O `zap servicos parar`, do instalador, para o vigia e todos os serviços.

#[cfg(windows)]
use std::time::Duration;

#[cfg(any(windows, test))]
use zap_regras::contas::PESSOAL;

/// De quanto em quanto tempo o vigia confere os serviços.
#[cfg(windows)]
pub(crate) const INTERVALO_VIGIA: Duration = Duration::from_secs(2);

/// O arquivo que marca a conta como desligada: o vigia não a liga.
#[cfg(windows)]
pub(crate) const MARCA_DESLIGADA: &str = "desligada";

/// O arquivo com o PID do `zap serve` da conta.
#[cfg(windows)]
pub(crate) const ARQUIVO_PID: &str = "zap.pid";

/// O arquivo na pasta da conta que pede ao `zap serve` dela o encerramento ordenado.
#[cfg(windows)]
pub(crate) const ARQUIVO_PARAR: &str = "zap.parar";

/// A variável com que o vigia sobe o `zap serve`: a pasta da conta que sumiu não é recriada.
#[cfg(windows)]
pub(crate) const VARIAVEL_VIGIA: &str = "ZAP_VIGIA";

/// O pedido traduzido de uma chamada ao `systemctl --user`.
#[cfg(any(windows, test))]
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Ordem {
    /// Liga o serviço da conta (e o mantém ligado).
    Ligar(String),
    /// Desliga o serviço da conta (e o mantém desligado).
    Desligar(String),
    /// Encerra o serviço da conta para o vigia ligar de novo.
    Reiniciar(String),
    /// Sobe a bandeja.
    SubirBandeja,
}

/// Traduz os argumentos do `systemctl --user` que o `zap` usa.
///
/// # Errors
///
/// O texto da falha, para pedido ou unit que o `zap` não usa.
#[cfg(any(windows, test))]
pub(crate) fn ordem(argumentos: &[&str]) -> Result<Ordem, String> {
    let conta = |unidade: &str| -> Result<String, String> {
        if unidade == "zap.service" {
            return Ok(PESSOAL.to_owned());
        }
        unidade
            .strip_prefix("zap@")
            .and_then(|resto| resto.strip_suffix(".service"))
            .filter(|nome| !nome.is_empty())
            .map(str::to_owned)
            .ok_or_else(|| format!("serviço desconhecido: {unidade}"))
    };
    match argumentos {
        ["enable", "--now", unidade] => conta(unidade).map(Ordem::Ligar),
        ["disable", "--now", unidade] => conta(unidade).map(Ordem::Desligar),
        ["restart", unidade] => conta(unidade).map(Ordem::Reiniciar),
        ["start", "zap-tray.service"] => Ok(Ordem::SubirBandeja),
        outro => Err(format!(
            "pedido de serviço desconhecido: {}",
            outro.join(" ")
        )),
    }
}

#[cfg(windows)]
pub(crate) use windows::{comando, conferir_ligada, controlar, gravar_pid, parada, travar_bandeja};

/// O `zap servicos` fora do Windows: lá quem cuida dos serviços é o systemd.
///
/// # Errors
///
/// Sempre: o comando é só do Windows.
#[cfg(not(windows))]
pub(crate) fn comando(
    _argumentos: &[String],
    _ctx: &mut crate::cli::Contexto<'_>,
) -> Result<(), crate::cli::ErroCli> {
    Err(crate::cli::ErroCli::Mensagem(
        "o zap servicos é só para o Windows; no Linux os serviços são do systemd \
         (systemctl --user status zap)"
            .to_owned(),
    ))
}

#[cfg(windows)]
mod windows {
    use std::collections::HashMap;
    use std::ffi::OsStr;
    use std::fs::{self, File, OpenOptions, TryLockError};
    use std::io::{self, Write as _};
    use std::os::windows::process::CommandExt as _;
    use std::path::{Path, PathBuf};
    use std::process::{Command, Stdio};
    use std::time::{Duration, Instant};

    use zap_servico::travar_instancia;
    use zap_sock::listar_contas;

    use super::{
        ARQUIVO_PARAR, ARQUIVO_PID, INTERVALO_VIGIA, MARCA_DESLIGADA, Ordem, VARIAVEL_VIGIA, ordem,
    };
    use crate::cli::{Contexto, ErroCli};
    use crate::pastas::{caminhos_conta, pasta_dados};

    /// Processo com console sem janela e fora do grupo do console de quem o criou.
    const SEM_CONSOLE: u32 = 0x0800_0000 | 0x0000_0200;
    /// Maior log antes de virar `.1`.
    const LIMITE_LOG: u64 = 10 << 20;
    /// De quanto em quanto tempo o vigia procura versão nova.
    const INTERVALO_ATUALIZACAO: Duration = Duration::from_hours(24);
    /// Quanto o serviço tem para o encerramento ordenado antes de ser encerrado à força.
    const ESPERA_ORDENADA: Duration = Duration::from_secs(20);
    /// Quanto o desligamento à força espera o serviço soltar a pasta.
    const ESPERA_DESLIGAR: Duration = Duration::from_secs(10);
    /// Quanto o `zap servicos parar` espera o vigia sair (ele confere a cada [`INTERVALO_VIGIA`]).
    const ESPERA_VIGIA: Duration = Duration::from_secs(10);
    /// De quanto em quanto tempo o `zap serve` procura o [`ARQUIVO_PARAR`].
    const INTERVALO_PARADA: Duration = Duration::from_millis(500);
    /// A maior espera para religar o serviço que cai logo depois de subir.
    const ESPERA_MAXIMA_RELIGAR: Duration = Duration::from_mins(5);
    /// O arquivo na pasta de dados que pede ao vigia para sair.
    const PARAR_VIGIA: &str = "servicos.parar";

    /// O `zap servicos`: o vigia, até a sessão acabar. Um só por usuário: o segundo sai em
    /// silêncio. `zap servicos parar` para o vigia e o serviço de cada conta.
    ///
    /// # Errors
    ///
    /// Falha ao criar a pasta de dados ou a trava do vigia, e o serviço que não parou.
    pub(crate) fn comando(argumentos: &[String], ctx: &mut Contexto<'_>) -> Result<(), ErroCli> {
        let raiz = pasta_dados(ctx.ambiente);
        match argumentos {
            [] => {}
            [parar] if parar == "parar" => return parar_tudo(&raiz).map_err(ErroCli::Mensagem),
            _ => {
                return Err(ErroCli::Mensagem("uso: zap servicos [parar]".to_owned()));
            }
        }
        crate::pastas::garantir_pasta(&raiz)?;
        let Some(_trava) = travar(&raiz.join("servicos.lock"))? else {
            return Ok(());
        };
        apagar_se_existe(&raiz.join(PARAR_VIGIA))?;
        let executavel = executavel(ctx.executavel.as_deref());
        subir_bandeja(&raiz, &executavel);
        let mut atualizacao: Option<Instant> = None;
        let mut religar = HashMap::new();
        loop {
            if raiz.join(PARAR_VIGIA).exists() {
                return Ok(());
            }
            if let Ok(contas) = listar_contas(&raiz) {
                for conta in contas {
                    let pausa = religar
                        .entry(conta.clone())
                        .or_insert_with(Religar::default);
                    if let Err(erro) = manter(&raiz, &conta, &executavel, pausa) {
                        log::warn!("serviço da conta {conta}: {erro}");
                    }
                }
            }
            if atualizacao.is_none_or(|ultima| ultima.elapsed() >= INTERVALO_ATUALIZACAO) {
                atualizacao = Some(Instant::now());
                let _ = iniciar(&executavel, ["atualizar", "--avisar"], None);
            }
            std::thread::sleep(INTERVALO_VIGIA);
        }
    }

    /// O `systemctl --user` do Windows: o pedido traduzido por [`ordem`].
    ///
    /// # Errors
    ///
    /// O texto da falha.
    pub(crate) fn controlar(argumentos: &[&str]) -> Result<(), String> {
        let raiz = pasta_dados(&|nome| std::env::var(nome).ok());
        let executavel = executavel(std::env::current_exe().ok().as_deref());
        let texto = |erro: io::Error| erro.to_string();
        match ordem(argumentos)? {
            Ordem::Ligar(conta) => {
                let pasta = pasta_da_conta(&raiz, &conta)?;
                match fs::remove_file(pasta.join(MARCA_DESLIGADA)) {
                    Err(erro) if erro.kind() != io::ErrorKind::NotFound => return Err(texto(erro)),
                    _ => {}
                }
                garantir_vigia(&raiz, &executavel).map_err(texto)
            }
            Ordem::Desligar(conta) => {
                let pasta = pasta_da_conta(&raiz, &conta)?;
                fs::write(pasta.join(MARCA_DESLIGADA), b"").map_err(texto)?;
                encerrar(&pasta)
            }
            Ordem::Reiniciar(conta) => {
                let pasta = pasta_da_conta(&raiz, &conta)?;
                encerrar(&pasta)?;
                garantir_vigia(&raiz, &executavel).map_err(texto)
            }
            Ordem::SubirBandeja => {
                subir_bandeja(&raiz, &executavel);
                garantir_vigia(&raiz, &executavel).map_err(texto)
            }
        }
    }

    /// Grava o PID do `zap serve` na pasta da conta, para o desligamento achar o processo.
    ///
    /// # Errors
    ///
    /// A falha ao gravar o arquivo.
    pub(crate) fn gravar_pid(pasta: &Path) -> io::Result<()> {
        fs::write(pasta.join(ARQUIVO_PID), std::process::id().to_string())
    }

    /// Recusa a conta marcada como desligada: o vigia pode tê-la ligado no instante em que ela
    /// foi desligada ou removida.
    ///
    /// # Errors
    ///
    /// A conta desligada.
    pub(crate) fn conferir_ligada(pasta: &Path) -> Result<(), ErroCli> {
        if pasta.join(MARCA_DESLIGADA).exists() {
            return Err(ErroCli::Mensagem(format!(
                "a conta de {} está desligada",
                pasta.display()
            )));
        }
        Ok(())
    }

    /// O pedido de encerramento ordenado do serviço da `pasta`: termina quando aparece o
    /// [`ARQUIVO_PARAR`]. O que sobrou de um serviço anterior é apagado antes.
    ///
    /// # Errors
    ///
    /// A falha ao apagar o pedido antigo.
    pub(crate) fn parada(pasta: &Path) -> io::Result<impl Future<Output = ()> + use<>> {
        let arquivo = pasta.join(ARQUIVO_PARAR);
        apagar_se_existe(&arquivo)?;
        Ok(async move {
            while !arquivo.exists() {
                tokio::time::sleep(INTERVALO_PARADA).await;
            }
            let _ = fs::remove_file(&arquivo);
        })
    }

    /// A trava da bandeja: uma só por usuário. `None` quando outra já está rodando.
    ///
    /// # Errors
    ///
    /// A falha ao abrir o arquivo da trava.
    pub(crate) fn travar_bandeja(raiz: &Path) -> io::Result<Option<File>> {
        travar(&raiz.join("tray.lock"))
    }

    /// O arquivo de `caminho` travado; `None` quando outro processo já o trava.
    fn travar(caminho: &Path) -> io::Result<Option<File>> {
        let arquivo = OpenOptions::new()
            .create(true)
            .read(true)
            .write(true)
            .truncate(false)
            .open(caminho)?;
        match arquivo.try_lock() {
            Ok(()) => Ok(Some(arquivo)),
            Err(TryLockError::WouldBlock) => Ok(None),
            Err(TryLockError::Error(erro)) => Err(erro),
        }
    }

    fn pasta_da_conta(raiz: &Path, conta: &str) -> Result<PathBuf, String> {
        caminhos_conta(raiz, conta)
            .map(|caminhos| caminhos.pasta)
            .map_err(|erro| erro.to_string())
    }

    /// As subidas seguidas do serviço de uma conta que caiu logo depois de subir.
    #[derive(Debug, Default)]
    struct Religar {
        subidas: u32,
        ultima: Option<Instant>,
    }

    impl Religar {
        /// A espera antes da próxima subida: dobra a cada queda, de [`INTERVALO_VIGIA`] até
        /// [`ESPERA_MAXIMA_RELIGAR`].
        fn espera(&self) -> Duration {
            let vezes = 1u32 << self.subidas.saturating_sub(1).min(8);
            (INTERVALO_VIGIA * vezes).min(ESPERA_MAXIMA_RELIGAR)
        }
    }

    /// Liga o serviço da conta se ele não está rodando nem marcado como desligado; o que cai
    /// seguidas vezes espera cada vez mais para subir de novo.
    fn manter(raiz: &Path, conta: &str, executavel: &Path, pausa: &mut Religar) -> io::Result<()> {
        let pasta = pasta_da_conta(raiz, conta).map_err(io::Error::other)?;
        if !pasta.is_dir() || pasta.join(MARCA_DESLIGADA).exists() {
            return Ok(());
        }
        if rodando(&pasta) {
            if pausa
                .ultima
                .is_some_and(|ultima| ultima.elapsed() >= ESPERA_MAXIMA_RELIGAR)
            {
                *pausa = Religar::default();
            }
            return Ok(());
        }
        if pausa
            .ultima
            .is_some_and(|ultima| ultima.elapsed() < pausa.espera())
        {
            return Ok(());
        }
        let log = abrir_log(&pasta.join("zap.log"))?;
        let argumentos = ["serve", "--conta", conta];
        iniciar_com(executavel, argumentos, Some(log), &[(VARIAVEL_VIGIA, "1")])?;
        pausa.subidas = pausa.subidas.saturating_add(1);
        pausa.ultima = Some(Instant::now());
        Ok(())
    }

    /// Apaga o arquivo; o que não existe já está apagado.
    fn apagar_se_existe(caminho: &Path) -> io::Result<()> {
        match fs::remove_file(caminho) {
            Err(erro) if erro.kind() != io::ErrorKind::NotFound => Err(erro),
            _ => Ok(()),
        }
    }

    /// Para o vigia e depois o serviço de cada conta (o vigia antes, para não religá-los).
    fn parar_tudo(raiz: &Path) -> Result<(), String> {
        if !raiz.is_dir() {
            return Ok(());
        }
        let texto = |erro: io::Error| erro.to_string();
        fs::write(raiz.join(PARAR_VIGIA), b"").map_err(texto)?;
        let limite = Instant::now() + ESPERA_VIGIA;
        while travar(&raiz.join("servicos.lock"))
            .map_err(texto)?
            .is_none()
        {
            if Instant::now() >= limite {
                return Err("o vigia (zapw servicos) não parou".to_owned());
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        let mut erros = Vec::new();
        for conta in listar_contas(raiz).unwrap_or_default() {
            if let Err(erro) = pasta_da_conta(raiz, &conta).and_then(|pasta| encerrar(&pasta)) {
                erros.push(erro);
            }
        }
        if erros.is_empty() {
            Ok(())
        } else {
            Err(erros.join("; "))
        }
    }

    /// Se algum `zap serve` ou `zap pair` segura a trava da pasta da conta.
    fn rodando(pasta: &Path) -> bool {
        // A trava conseguida aqui sai logo em seguida; a pasta que nem existe não tem serviço.
        pasta.is_dir() && travar_instancia(pasta).is_err()
    }

    /// Pede o encerramento ordenado do `zap serve` da conta e espera a trava da pasta soltar;
    /// passado [`ESPERA_ORDENADA`], encerra à força o processo do PID gravado.
    fn encerrar(pasta: &Path) -> Result<(), String> {
        if !rodando(pasta) {
            return Ok(());
        }
        fs::write(pasta.join(ARQUIVO_PARAR), b"").map_err(|erro| erro.to_string())?;
        if esperar_soltar(pasta, ESPERA_ORDENADA) {
            return Ok(());
        }
        let pid = fs::read_to_string(pasta.join(ARQUIVO_PID))
            .ok()
            .and_then(|texto| texto.trim().parse::<u32>().ok())
            .ok_or_else(|| format!("o serviço de {} não gravou o PID", pasta.display()))?;
        // O PID gravado pode ser de um serviço que já saiu e ter passado a outro programa (quem
        // segura a pasta pode ser um `zap pair`, que não grava PID).
        if !e_do_zap(pid)? {
            return Err(format!(
                "o serviço de {} não parou e o PID gravado não é do zap",
                pasta.display()
            ));
        }
        let saida = Command::new("taskkill")
            .args(["/PID", &pid.to_string(), "/F"])
            .creation_flags(SEM_CONSOLE)
            .output()
            .map_err(|erro| erro.to_string())?;
        if !saida.status.success() {
            return Err(String::from_utf8_lossy(&saida.stderr).trim().to_owned());
        }
        if esperar_soltar(pasta, ESPERA_DESLIGAR) {
            Ok(())
        } else {
            Err(format!("o serviço de {} não parou", pasta.display()))
        }
    }

    /// Espera até `prazo` a trava da pasta soltar; `false` se ela continuou presa.
    fn esperar_soltar(pasta: &Path, prazo: Duration) -> bool {
        let limite = Instant::now() + prazo;
        while rodando(pasta) {
            if Instant::now() >= limite {
                return false;
            }
            std::thread::sleep(Duration::from_millis(100));
        }
        true
    }

    /// Se o processo `pid` é um `zap.exe`, pela lista do `tasklist`.
    fn e_do_zap(pid: u32) -> Result<bool, String> {
        let saida = Command::new("tasklist")
            .args(["/FI", &format!("PID eq {pid}"), "/FO", "CSV", "/NH"])
            .creation_flags(SEM_CONSOLE)
            .output()
            .map_err(|erro| erro.to_string())?;
        let linha = String::from_utf8_lossy(&saida.stdout);
        let nome = linha
            .split(',')
            .next()
            .unwrap_or_default()
            .trim()
            .trim_matches('"');
        Ok(nome.eq_ignore_ascii_case("zap.exe"))
    }

    /// Sobe o vigia, se ele não estiver rodando.
    fn garantir_vigia(raiz: &Path, executavel: &Path) -> io::Result<()> {
        crate::pastas::garantir_pasta(raiz)?;
        if travar(&raiz.join("servicos.lock"))?.is_none() {
            return Ok(());
        }
        iniciar(executavel, ["servicos"], None)
    }

    /// Sobe a bandeja, se ela não estiver rodando.
    fn subir_bandeja(raiz: &Path, executavel: &Path) {
        let livre = travar_bandeja(raiz).map(|trava| trava.is_some());
        if matches!(livre, Ok(true))
            && let Err(erro) = abrir_log(&raiz.join("tray.log"))
                .and_then(|log| iniciar(executavel, ["tray"], Some(log)))
        {
            log::warn!("não foi possível subir a bandeja: {erro}");
        }
    }

    /// O `zap.exe` que roda agora (o vigia e os serviços partem dele, sem janela de console).
    fn executavel(atual: Option<&Path>) -> PathBuf {
        atual.map_or_else(|| PathBuf::from("zap.exe"), Path::to_path_buf)
    }

    /// Parte o `executavel` sem janela de console e sem esperar por ele; a saída vai para o
    /// `log`. Os programas de console que ele chamar (ffmpeg, curl) também ficam sem janela.
    fn iniciar<I, S>(executavel: &Path, argumentos: I, log: Option<File>) -> io::Result<()>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        iniciar_com(executavel, argumentos, log, &[])
    }

    /// [`iniciar`] com as variáveis de `ambiente` a mais.
    fn iniciar_com<I, S>(
        executavel: &Path,
        argumentos: I,
        log: Option<File>,
        ambiente: &[(&str, &str)],
    ) -> io::Result<()>
    where
        I: IntoIterator<Item = S>,
        S: AsRef<OsStr>,
    {
        let mut comando = Command::new(executavel);
        comando
            .args(argumentos)
            .envs(ambiente.iter().copied())
            .stdin(Stdio::null())
            .creation_flags(SEM_CONSOLE);
        match log {
            Some(log) => {
                comando.stdout(log.try_clone()?).stderr(log);
            }
            None => {
                comando.stdout(Stdio::null()).stderr(Stdio::null());
            }
        }
        comando.spawn().map(drop)
    }

    /// O log em modo de acréscimo; o que passou de [`LIMITE_LOG`] vira `.1`.
    fn abrir_log(caminho: &Path) -> io::Result<File> {
        if fs::metadata(caminho).is_ok_and(|m| m.len() > LIMITE_LOG) {
            let _ = fs::rename(caminho, caminho.with_extension("log.1"));
        }
        let mut arquivo = OpenOptions::new().create(true).append(true).open(caminho)?;
        writeln!(arquivo)?;
        Ok(arquivo)
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn os_pedidos_do_zap_viram_ordens_para_o_vigia() {
        assert_eq!(
            ordem(&["enable", "--now", "zap@loja.service"]),
            Ok(Ordem::Ligar("loja".to_owned()))
        );
        assert_eq!(
            ordem(&["disable", "--now", "zap@loja.service"]),
            Ok(Ordem::Desligar("loja".to_owned()))
        );
        assert_eq!(
            ordem(&["restart", "zap@agentes.service"]),
            Ok(Ordem::Reiniciar("agentes".to_owned()))
        );
        assert_eq!(
            ordem(&["restart", "zap.service"]),
            Ok(Ordem::Reiniciar(PESSOAL.to_owned()))
        );
        assert_eq!(
            ordem(&["start", "zap-tray.service"]),
            Ok(Ordem::SubirBandeja)
        );
    }

    #[test]
    fn pedido_ou_unit_desconhecida_e_recusada() {
        for argumentos in [
            &["stop", "zap@loja.service"][..],
            &["restart", "zap@.service"],
            &["restart", "outro.service"],
            &["start", "zap.service"],
            &[],
        ] {
            assert!(ordem(argumentos).is_err(), "{argumentos:?}");
        }
    }
}
