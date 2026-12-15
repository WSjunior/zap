//! A janela do cliente nativo: abre o `zap-cliente` num escopo próprio do systemd, uma janela
//! só, ou traz para frente a que já está aberta.

use std::ffi::OsString;
use std::io;
use std::path::{Path, PathBuf};

use jiff::{SignedDuration, Timestamp};
use serde::Deserialize;

use zap_regras::contas::{Local, classe_janela};

/// Quanto o cliente pode levar para mostrar a janela depois de aberto: cliques nesse meio-tempo
/// não abrem outra.
pub(crate) const ESPERA_JANELA: SignedDuration = SignedDuration::from_secs(15);
/// Os argumentos do `systemd-run` antes do comando: escopo próprio, recolhido ao terminar.
const ESCOPO_PROPRIO: [&str; 5] = ["--user", "--scope", "--collect", "--quiet", "--"];

/// Falha ao mostrar a janela.
#[derive(Debug, thiserror::Error)]
pub enum ErroJanela {
    /// Nem `--cliente` nem a procura acharam o `zap-cliente`.
    #[error("cliente nativo zap-cliente não encontrado (nem ao lado do zap nem no PATH)")]
    SemCliente,
    /// O processo do cliente não partiu.
    #[error("abrindo o cliente {cliente}: {origem}")]
    Abrindo {
        cliente: String,
        #[source]
        origem: io::Error,
    },
    /// O Hyprland recusou os dois dispatches de foco.
    #[error("o Hyprland não focou a janela {0}")]
    Foco(String),
}

/// Abre o `zap-cliente` com o `socket` da conta ou traz para frente a janela que já está aberta
/// (o `zap abrir`, o mesmo que o clique no ícone). Sem `cliente`, falha.
///
/// # Errors
///
/// [`ErroJanela::SemCliente`] sem o cliente, [`ErroJanela::Abrindo`] quando o processo não parte
/// e [`ErroJanela::Foco`] quando o Hyprland recusa o foco da janela aberta.
pub fn abrir_janela(cliente: Option<PathBuf>, socket: PathBuf) -> Result<(), ErroJanela> {
    let systemd_run = procurar_no_path("systemd-run", std::env::var_os("PATH"));
    Janela::new(cliente, socket, systemd_run).mostrar(&mut Hyprland, Timestamp::now())
}

/// O que a [`Janela`] pede ao desktop; os testes trocam por um dublê.
pub(crate) trait Desktop {
    /// Endereço da janela do cliente com essa classe, se ela está aberta.
    fn achar(&mut self, classe: &str) -> Option<String>;
    /// Traz a janela para frente; diz se o compositor aceitou.
    fn focar(&mut self, endereco: &str) -> bool;
    /// Parte o processo, sem esperar por ele.
    fn iniciar(&mut self, comando: &[OsString]) -> io::Result<()>;
}

/// A janela do cliente: abre uma só, mesmo com cliques seguidos antes de ela aparecer.
#[derive(Debug)]
pub(crate) struct Janela {
    cliente: Option<PathBuf>,
    socket: PathBuf,
    /// A classe da janela da conta do `socket`.
    classe: String,
    systemd_run: Option<PathBuf>,
    /// Até quando um clique não abre outra janela (o cliente ainda está abrindo).
    abrindo_ate: Option<Timestamp>,
}

impl Janela {
    pub(crate) fn new(
        cliente: Option<PathBuf>,
        socket: PathBuf,
        systemd_run: Option<PathBuf>,
    ) -> Self {
        Self {
            cliente,
            classe: classe_janela(&Local::do_socket(&socket).nome),
            socket,
            systemd_run,
            abrindo_ate: None,
        }
    }

    /// Abre o cliente com o socket; se a janela já estiver aberta, traz para frente.
    pub(crate) fn mostrar(
        &mut self,
        desktop: &mut impl Desktop,
        agora: Timestamp,
    ) -> Result<(), ErroJanela> {
        if let Some(endereco) = desktop.achar(&self.classe) {
            self.abrindo_ate = None;
            if desktop.focar(&endereco) {
                Ok(())
            } else {
                Err(ErroJanela::Foco(endereco))
            }
        } else if self.abrindo_ate.is_some_and(|ate| agora < ate) {
            // A janela já está abrindo.
            Ok(())
        } else {
            let comando = self.comando_cliente()?;
            desktop
                .iniciar(&comando)
                .map_err(|origem| ErroJanela::Abrindo {
                    cliente: self
                        .cliente
                        .as_deref()
                        .unwrap_or(Path::new(""))
                        .display()
                        .to_string(),
                    origem,
                })?;
            self.abrindo_ate = Some(agora + ESPERA_JANELA);
            Ok(())
        }
    }

    /// A linha do cliente nativo, num escopo próprio do systemd quando há `systemd-run`: sem
    /// isso o cliente fica dentro do serviço `zap-tray`, e reiniciar o tray (numa atualização,
    /// por exemplo) fecharia a janela.
    fn comando_cliente(&self) -> Result<Vec<OsString>, ErroJanela> {
        let cliente = self.cliente.as_ref().ok_or(ErroJanela::SemCliente)?;
        let mut comando = Vec::new();
        if let Some(systemd_run) = &self.systemd_run {
            comando.push(systemd_run.clone().into_os_string());
            comando.extend(ESCOPO_PROPRIO.map(OsString::from));
        }
        comando.push(cliente.clone().into_os_string());
        comando.push(self.socket.clone().into_os_string());
        Ok(comando)
    }
}

/// O desktop de verdade: Hyprland pelo `hyprctl` e processos à parte.
#[derive(Debug, Default)]
pub(crate) struct Hyprland;

impl Desktop for Hyprland {
    fn achar(&mut self, classe: &str) -> Option<String> {
        let saida = std::process::Command::new("hyprctl")
            .args(["-j", "clients"])
            .output()
            .ok()?;
        janela_do_app(&saida.stdout, classe)
    }

    fn focar(&mut self, endereco: &str) -> bool {
        for dispatch in dispatches_de_foco(endereco) {
            let aceito = std::process::Command::new("hyprctl")
                .args(["dispatch", &dispatch])
                .output()
                .is_ok_and(|saida| {
                    saida.status.success() && String::from_utf8_lossy(&saida.stdout).trim() == "ok"
                });
            if aceito {
                return true;
            }
        }
        false
    }

    fn iniciar(&mut self, comando: &[OsString]) -> io::Result<()> {
        use std::os::unix::process::CommandExt;

        let Some((programa, argumentos)) = comando.split_first() else {
            return Err(io::Error::new(io::ErrorKind::InvalidInput, "comando vazio"));
        };
        // Grupo de processos próprio: fechar o tray não fecha o cliente.
        let mut filho = std::process::Command::new(programa)
            .args(argumentos)
            .process_group(0)
            .spawn()?;
        std::thread::spawn(move || filho.wait());
        Ok(())
    }
}

/// Uma janela do `hyprctl -j clients`.
#[derive(Debug, Deserialize)]
struct ClienteHypr {
    #[serde(rename = "address")]
    endereco: String,
    #[serde(rename = "class")]
    classe: String,
}

/// Acha, na saída do `hyprctl -j clients`, a janela do cliente nativo pela `classe` exata.
pub(crate) fn janela_do_app(clientes_json: &[u8], classe: &str) -> Option<String> {
    let clientes: Vec<ClienteHypr> = serde_json::from_slice(clientes_json).ok()?;
    clientes
        .into_iter()
        .find(|c| c.classe == classe)
        .map(|c| c.endereco)
}

/// Os dispatches de foco, na ordem: o Hyprland com config Lua só aceita a sintaxe `hl.dsp`; a
/// antiga fica como alternativa para a config em texto.
pub(crate) fn dispatches_de_foco(endereco: &str) -> [String; 2] {
    [
        format!(r#"hl.dsp.focus({{ window = "address:{endereco}" }})"#),
        format!("focuswindow address:{endereco}"),
    ]
}

/// O caminho do programa no `PATH`: o primeiro arquivo executável.
pub fn procurar_no_path(nome: &str, path: Option<OsString>) -> Option<PathBuf> {
    std::env::split_paths(&path?)
        .map(|pasta| pasta.join(nome))
        .find(|caminho| executavel(caminho))
}

fn executavel(caminho: &Path) -> bool {
    use std::os::unix::fs::PermissionsExt;

    std::fs::metadata(caminho).is_ok_and(|m| m.is_file() && m.permissions().mode() & 0o111 != 0)
}

#[cfg(test)]
mod tests {
    use std::cell::Cell;
    use std::rc::Rc;

    use super::*;

    /// Simula o Hyprland: a janela só aparece um tempo depois de o cliente partir.
    struct DesktopFalso {
        agora: Rc<Cell<Timestamp>>,
        aparece_em: Option<Timestamp>,
        sempre_aberta: bool,
        nunca_aparece: bool,
        iniciados: Vec<String>,
        focada: Option<String>,
        procurada: String,
    }

    impl DesktopFalso {
        fn new(agora: &Rc<Cell<Timestamp>>) -> Self {
            Self {
                agora: Rc::clone(agora),
                aparece_em: None,
                sempre_aberta: false,
                nunca_aparece: false,
                iniciados: Vec::new(),
                focada: None,
                procurada: String::new(),
            }
        }
    }

    impl Desktop for DesktopFalso {
        fn achar(&mut self, classe: &str) -> Option<String> {
            classe.clone_into(&mut self.procurada);
            let apareceu = self
                .aparece_em
                .is_some_and(|em| !self.nunca_aparece && self.agora.get() >= em);
            (self.sempre_aberta || apareceu).then(|| "0x1".to_owned())
        }

        fn focar(&mut self, endereco: &str) -> bool {
            self.focada = Some(endereco.to_owned());
            true
        }

        fn iniciar(&mut self, comando: &[OsString]) -> io::Result<()> {
            let linha: Vec<_> = comando.iter().map(|a| a.to_string_lossy()).collect();
            self.iniciados.push(linha.join(" "));
            self.aparece_em = Some(self.agora.get() + SignedDuration::from_secs(3));
            Ok(())
        }
    }

    fn instante(segundos: i64) -> Timestamp {
        Timestamp::from_second(segundos).expect("instante válido")
    }

    fn janela() -> Janela {
        Janela::new(
            Some(PathBuf::from("/opt/zap/zap-cliente")),
            PathBuf::from("/run/zap.sock"),
            None,
        )
    }

    #[test]
    fn cliques_repetidos_enquanto_abre_nao_abrem_outra_janela() {
        let agora = Rc::new(Cell::new(instante(1000)));
        let mut desktop = DesktopFalso::new(&agora);
        let mut janela = janela();
        for _ in 0..5 {
            // Cliques seguidos antes de a janela aparecer.
            janela.mostrar(&mut desktop, agora.get()).expect("mostrar");
            agora.set(agora.get() + SignedDuration::from_millis(300));
        }
        assert_eq!(desktop.iniciados.len(), 1);
        agora.set(agora.get() + ESPERA_JANELA + SignedDuration::from_secs(1));
        janela.mostrar(&mut desktop, agora.get()).expect("mostrar");
        assert_eq!(
            desktop.iniciados.len(),
            1,
            "com a janela aberta não abre outra"
        );
        assert_eq!(desktop.focada.as_deref(), Some("0x1"));
    }

    #[test]
    fn janela_aberta_vem_para_frente() {
        let agora = Rc::new(Cell::new(instante(1000)));
        let mut desktop = DesktopFalso::new(&agora);
        desktop.sempre_aberta = true;
        janela()
            .mostrar(&mut desktop, agora.get())
            .expect("mostrar");
        assert_eq!(desktop.focada.as_deref(), Some("0x1"));
        assert!(
            desktop.iniciados.is_empty(),
            "não deveria abrir outra janela"
        );
    }

    #[test]
    fn abre_de_novo_se_a_janela_nunca_apareceu() {
        let agora = Rc::new(Cell::new(instante(1000)));
        let mut desktop = DesktopFalso::new(&agora);
        // O cliente falhou ou a janela foi fechada.
        desktop.nunca_aparece = true;
        let mut janela = janela();
        janela.mostrar(&mut desktop, agora.get()).expect("mostrar");
        agora.set(agora.get() + ESPERA_JANELA + SignedDuration::from_secs(1));
        janela.mostrar(&mut desktop, agora.get()).expect("mostrar");
        assert_eq!(
            desktop.iniciados.len(),
            2,
            "passado o prazo, tenta abrir de novo"
        );
    }

    #[test]
    fn acha_a_janela_do_cliente_nativo_pelo_app_id() {
        let clientes = br#"[{"address":"0x9","class":"zap","title":"zap"}]"#;
        assert_eq!(janela_do_app(clientes, "zap").as_deref(), Some("0x9"));
        let outras =
            br#"[{"address":"0x2","class":"zapzap"},{"address":"0x3","class":"zap-loja"}]"#;
        assert_eq!(
            janela_do_app(outras, "zap"),
            None,
            "só a classe exata zap é da conta pessoal"
        );
        assert_eq!(janela_do_app(outras, "zap-loja").as_deref(), Some("0x3"));
    }

    #[test]
    fn cada_conta_procura_a_janela_dela() {
        let agora = Rc::new(Cell::new(instante(1000)));
        let mut desktop = DesktopFalso::new(&agora);
        Janela::new(
            Some(PathBuf::from("/opt/zap/zap-cliente")),
            PathBuf::from("/dados/zap/contas/loja/zap.sock"),
            None,
        )
        .mostrar(&mut desktop, agora.get())
        .expect("mostrar");
        assert_eq!(desktop.procurada, "zap-loja");
    }

    #[test]
    fn cliente_nativo_abre_com_o_socket() {
        let agora = Rc::new(Cell::new(instante(1000)));
        let mut desktop = DesktopFalso::new(&agora);
        janela()
            .mostrar(&mut desktop, agora.get())
            .expect("mostrar");
        assert_eq!(desktop.iniciados, ["/opt/zap/zap-cliente /run/zap.sock"]);
    }

    #[test]
    fn cliente_nativo_abre_fora_do_servico_do_tray() {
        let janela = Janela::new(
            Some(PathBuf::from("/opt/zap/zap-cliente")),
            PathBuf::from("/run/zap.sock"),
            Some(PathBuf::from("/usr/bin/systemd-run")),
        );
        let comando = janela.comando_cliente().expect("comando");
        let linha: Vec<_> = comando.iter().map(|a| a.to_string_lossy()).collect();
        assert_eq!(
            linha.join(" "),
            "/usr/bin/systemd-run --user --scope --collect --quiet -- /opt/zap/zap-cliente /run/zap.sock"
        );
    }

    #[test]
    fn sem_cliente_nao_abre_nada() {
        let agora = Rc::new(Cell::new(instante(1000)));
        let mut desktop = DesktopFalso::new(&agora);
        let mut janela = Janela::new(None, PathBuf::from("/run/zap.sock"), None);
        let erro = janela
            .mostrar(&mut desktop, agora.get())
            .expect_err("sem cliente");
        assert_eq!(
            erro.to_string(),
            "cliente nativo zap-cliente não encontrado (nem ao lado do zap nem no PATH)"
        );
        assert!(desktop.iniciados.is_empty());
    }

    #[test]
    fn foco_tenta_o_dispatch_lua_e_depois_o_antigo() {
        assert_eq!(
            dispatches_de_foco("0xabc"),
            [
                r#"hl.dsp.focus({ window = "address:0xabc" })"#.to_owned(),
                "focuswindow address:0xabc".to_owned(),
            ]
        );
    }

    #[test]
    fn procura_o_executavel_no_path() {
        use std::os::unix::fs::PermissionsExt;

        let pasta = tempfile::tempdir().expect("pasta");
        let sem_permissao = pasta.path().join("a");
        let com_permissao = pasta.path().join("b");
        std::fs::create_dir(&sem_permissao).expect("pasta a");
        std::fs::create_dir(&com_permissao).expect("pasta b");
        std::fs::write(sem_permissao.join("systemd-run"), "").expect("arquivo");
        let programa = com_permissao.join("systemd-run");
        std::fs::write(&programa, "").expect("arquivo");
        std::fs::set_permissions(&programa, std::fs::Permissions::from_mode(0o755))
            .expect("permissão");
        let path = std::env::join_paths([&sem_permissao, &com_permissao]).expect("PATH");
        assert_eq!(
            procurar_no_path("systemd-run", Some(path.clone())),
            Some(programa)
        );
        assert_eq!(procurar_no_path("zap-cliente", Some(path)), None);
        assert_eq!(procurar_no_path("systemd-run", None), None);
    }
}
