//! `zap contas`: as contas deste computador. Cada conta além da pessoal é uma pasta em `contas/`
//! e uma instância da unit `zap@.service`; a conta de agente tem também o `conta.toml` com o dono,
//! os autorizados e os grupos autorizados.

use std::fs;
use std::path::{Path, PathBuf};
use std::time::Duration;

use clap::Parser;

use zap_api::EstadoConexao;
use zap_regras::agente::Politica;
use zap_regras::contas::{PESSOAL, e_principal, nome_valido, proxima};
use zap_sock::{
    arquivo_da_conta, desmarcar_conta, gravar_conta, ler_conta, listar_contas, restaurar_conta,
};

use crate::cli::{Contexto, ErroCli, ErroDeFlag, analisar, pasta_de};
use crate::pastas::{caminhos_conta, garantir_pasta};

/// O uso do comando.
const USO: &str = "uso: zap contas [listar | adicionar [nome] [--agente --dono <número>] | \
                   remover <nome> [--forcar] | agente <nome> [--dono <número>] \
                   [--autorizados <n,n>] [--grupos <g,g>] [--desmarcar]] [--data <pasta>] \
                   [--sem-servico]";

/// Quanto o serviço da conta nova pode levar para atender no socket.
const ESPERA_SERVICO: Duration = Duration::from_secs(20);

/// `zap contas`: lista, cria, remove e marca como de agente as contas deste computador.
#[derive(Debug, Parser)]
struct ArgsContas {
    /// O que fazer: listar, adicionar, remover ou agente.
    #[arg(default_value = "listar")]
    acao: String,
    /// O nome da conta.
    nome: Option<String>,
    /// Remove mesmo com a conta conectada ou com o serviço parado.
    #[arg(long)]
    forcar: bool,
    /// Na criação: a conta nasce como conta de agente.
    #[arg(long)]
    agente: bool,
    /// O dono da conta de agente: recebe os avisos e os menus de aprovação.
    #[arg(long, allow_hyphen_values = true)]
    dono: Option<String>,
    /// Quem mais pode fazer pedidos, separados por vírgula (vazio limpa a lista).
    #[arg(long, value_delimiter = ',', allow_hyphen_values = true)]
    autorizados: Option<Vec<String>>,
    /// Os grupos em que a menção à conta vale como pedido, separados por vírgula (vazio limpa).
    #[arg(long, value_delimiter = ',', allow_hyphen_values = true)]
    grupos: Option<Vec<String>>,
    /// Tira a marca de conta de agente.
    #[arg(long)]
    desmarcar: bool,
    /// A pasta de dados; sem ela, a padrão.
    #[arg(long)]
    data: Option<PathBuf>,
    /// Não liga, desliga nem reinicia o serviço da conta: quem cuida do processo é outro programa.
    #[arg(long)]
    sem_servico: bool,
}

impl ArgsContas {
    /// A política pedida, partindo da `atual` (o que não foi informado fica como está). O dono
    /// trocado não continua autorizado.
    fn politica(&self, atual: Option<&Politica>) -> Result<Politica, ErroCli> {
        let dono = self
            .dono
            .clone()
            .or_else(|| atual.map(|p| p.dono().to_owned()))
            .unwrap_or_default();
        let autorizados = match (&self.autorizados, atual) {
            (Some(lista), _) => sem_vazios(lista),
            (None, Some(p)) => p.outros_autorizados().cloned().collect(),
            (None, None) => Vec::new(),
        };
        let grupos = match (&self.grupos, atual) {
            (Some(lista), _) => sem_vazios(lista),
            (None, Some(p)) => p.grupos().to_vec(),
            (None, None) => Vec::new(),
        };
        Politica::nova(&dono, &autorizados, &grupos)
            .map_err(|erro| ErroCli::Mensagem(erro.to_string()))
    }

    /// Se alguma opção da política foi informada.
    fn muda_politica(&self) -> bool {
        self.dono.is_some() || self.autorizados.is_some() || self.grupos.is_some()
    }
}

/// A lista sem os itens vazios (`--grupos ""` limpa a lista).
fn sem_vazios(lista: &[String]) -> Vec<String> {
    lista
        .iter()
        .map(|item| item.trim().to_owned())
        .filter(|item| !item.is_empty())
        .collect()
}

/// `zap contas [listar | adicionar [nome] | remover <nome>]`.
///
/// # Errors
///
/// Uso errado, nome inválido ou repetido, conta conectada na remoção e a falha do systemd ou do
/// serviço que não respondeu.
pub(crate) fn comando(argumentos: &[String], ctx: &mut Contexto<'_>) -> Result<(), ErroCli> {
    let args: ArgsContas = analisar("contas", argumentos, ErroDeFlag::Sair, ctx)?;
    // As units usam a pasta padrão: noutra, mexer nelas atingiria a conta de mesmo nome dela.
    if args.data.is_some() && !args.sem_servico && args.acao != "listar" {
        return Err(ErroCli::Mensagem(
            "--data só vale com --sem-servico: o serviço das contas usa a pasta padrão".to_owned(),
        ));
    }
    let raiz = pasta_de(args.data.clone(), ctx);
    match (args.acao.as_str(), args.nome.clone()) {
        ("listar", None) => listar(&raiz, ctx),
        ("adicionar", _) if !args.agente && args.muda_politica() => Err(ErroCli::Mensagem(
            "--dono, --autorizados e --grupos só valem com --agente".to_owned(),
        )),
        ("adicionar", nome) => {
            let politica = if args.agente {
                Some(args.politica(None)?)
            } else {
                None
            };
            adicionar(&raiz, nome, politica.as_ref(), args.sem_servico, ctx)
        }
        ("remover", Some(nome)) => remover(&raiz, &nome, &args, ctx),
        ("agente", Some(nome)) => agente(&raiz, &nome, &args, ctx),
        _ => Err(ErroCli::Mensagem(USO.to_owned())),
    }
}

fn listar(raiz: &Path, ctx: &mut Contexto<'_>) -> Result<(), ErroCli> {
    for nome in listar_contas(raiz)? {
        let socket = caminhos_conta(raiz, &nome)?.socket;
        let situacao = match ctx.socket.estado(&socket, Duration::ZERO) {
            Err(_) => "serviço parado",
            Ok(estado) => situacao(&estado),
        };
        match ler_conta(raiz, &nome) {
            Ok(None) => writeln!(ctx.saida, "{nome}\t{situacao}")?,
            Ok(Some(_)) => writeln!(ctx.saida, "{nome}\t{situacao}\tagente")?,
            Err(_) => writeln!(
                ctx.saida,
                "{nome}\t{situacao}\tagente (conta.toml inválido)"
            )?,
        }
    }
    Ok(())
}

fn situacao(estado: &EstadoConexao) -> &'static str {
    if estado.pareamento.is_some() {
        "falta conectar ao WhatsApp"
    } else if estado.conectado {
        "conectada"
    } else {
        "desconectada"
    }
}

/// Cria a pasta (com a marca de agente, quando há `politica`), liga o serviço e espera ele
/// atender; a saída é o nome da conta. Sem serviço, a conta não fica criada. Com `sem_servico`,
/// só cria a pasta e a marca.
fn adicionar(
    raiz: &Path,
    nome: Option<String>,
    politica: Option<&Politica>,
    sem_servico: bool,
    ctx: &mut Contexto<'_>,
) -> Result<(), ErroCli> {
    let existentes = listar_contas(raiz)?;
    let nome = nome.unwrap_or_else(|| proxima(&existentes));
    if existentes.contains(&nome) {
        return Err(ErroCli::Mensagem(format!("a conta {nome} já existe")));
    }
    let caminhos = caminhos_conta(raiz, &nome)?;
    garantir_pasta(&caminhos.pasta)?;
    // A marca vem antes do serviço: ele decide o papel da conta ao subir.
    if let Some(politica) = politica
        && let Err(erro) = gravar_conta(raiz, &nome, politica)
    {
        let _ = fs::remove_dir(&caminhos.pasta);
        return Err(erro.into());
    }
    if sem_servico {
        writeln!(ctx.saida, "{nome}")?;
        return Ok(());
    }
    let unidade = unidade(&nome);
    if let Err(erro) = (ctx.systemctl)(&["enable", "--now", &unidade]) {
        // A pasta acabou de ser criada: só sai se ainda estiver vazia (a marca sai antes).
        let _ = desmarcar_conta(raiz, &nome);
        let _ = fs::remove_dir(&caminhos.pasta);
        return Err(ErroCli::Mensagem(format!(
            "não foi possível ligar o serviço {unidade}: {erro}"
        )));
    }
    ctx.socket.estado(&caminhos.socket, ESPERA_SERVICO)?;
    writeln!(ctx.saida, "{nome}")?;
    Ok(())
}

/// Desliga o serviço (fora com `--sem-servico`) e apaga os dados da conta. Sem `--forcar`, só a
/// conta que não está no WhatsApp: a conectada perderia o histórico guardado aqui.
fn remover(raiz: &Path, nome: &str, args: &ArgsContas, ctx: &mut Contexto<'_>) -> Result<(), ErroCli> {
    if nome == PESSOAL || !nome_valido(nome) || !listar_contas(raiz)?.iter().any(|c| c == nome) {
        return Err(ErroCli::Mensagem(format!(
            "não há uma conta {nome} que possa ser removida"
        )));
    }
    let caminhos = caminhos_conta(raiz, nome)?;
    if !args.forcar {
        let estado = ctx.socket.estado(&caminhos.socket, Duration::ZERO)?;
        if estado.pareamento.is_none() {
            return Err(ErroCli::Mensagem(format!(
                "a conta {nome} está conectada ao WhatsApp; desconecte no celular, em Aparelhos \
                 conectados, ou use --forcar (o histórico guardado aqui é apagado)"
            )));
        }
    }
    if !args.sem_servico {
        let unidade = unidade(nome);
        (ctx.systemctl)(&["disable", "--now", &unidade]).map_err(|erro| {
            ErroCli::Mensagem(format!(
                "não foi possível desligar o serviço {unidade}: {erro}"
            ))
        })?;
    }
    fs::remove_dir_all(&caminhos.pasta)?;
    writeln!(ctx.saida, "conta {nome} removida")?;
    Ok(())
}

/// `zap contas agente <nome>`: sem opções, mostra a política; com elas, grava o `conta.toml`
/// mudando só o informado; com `--desmarcar`, apaga a marca. Marcar ou desmarcar reinicia o
/// serviço da conta, que decide o papel ao subir; mudar uma conta já marcada não precisa (o
/// serviço relê o arquivo).
fn agente(
    raiz: &Path,
    nome: &str,
    args: &ArgsContas,
    ctx: &mut Contexto<'_>,
) -> Result<(), ErroCli> {
    if e_principal(nome) {
        return Err(ErroCli::Mensagem(
            "a conta principal não pode ser conta de agente".to_owned(),
        ));
    }
    if !nome_valido(nome) || !listar_contas(raiz)?.iter().any(|c| c == nome) {
        return Err(ErroCli::Mensagem(format!("não há uma conta {nome}")));
    }
    if !args.desmarcar && !args.muda_politica() {
        return mostrar(ler_conta(raiz, nome)?.as_ref(), ctx);
    }
    if args.desmarcar && args.muda_politica() {
        return Err(ErroCli::Mensagem(
            "--desmarcar não combina com --dono, --autorizados ou --grupos".to_owned(),
        ));
    }
    // O conteúdo de antes, para desfazer a mudança quando o serviço não reinicia.
    let anterior = fs::read(arquivo_da_conta(raiz, nome)?).ok();
    let lida = ler_conta(raiz, nome);
    if args.desmarcar {
        // O arquivo inválido também conta como marca: o serviço não sobe com ele.
        let marcada = !matches!(lida, Ok(None));
        desmarcar_conta(raiz, nome)?;
        if marcada {
            trocar_papel(raiz, nome, anterior.as_deref(), args, ctx)?;
        }
        writeln!(ctx.saida, "conta {nome} desmarcada")?;
        return Ok(());
    }
    // O arquivo inválido não serve de base; o que não foi informado parte do zero.
    let atual = lida.unwrap_or(None);
    let politica = args.politica(atual.as_ref())?;
    gravar_conta(raiz, nome, &politica)?;
    if atual.is_none() {
        trocar_papel(raiz, nome, anterior.as_deref(), args, ctx)?;
    }
    mostrar(Some(&politica), ctx)
}

/// A política da conta, uma linha por campo (os autorizados sem o dono).
fn mostrar(politica: Option<&Politica>, ctx: &mut Contexto<'_>) -> Result<(), ErroCli> {
    let Some(p) = politica else {
        writeln!(ctx.saida, "conta comum")?;
        return Ok(());
    };
    let autorizados: Vec<&str> = p.outros_autorizados().map(String::as_str).collect();
    writeln!(
        ctx.saida,
        "conta de agente\ndono\t{}\nautorizados\t{}\ngrupos\t{}",
        p.dono(),
        autorizados.join(","),
        p.grupos().join(",")
    )?;
    Ok(())
}

/// O serviço só vê o papel novo ao subir: reinicia o da conta ou, com `--sem-servico`, avisa que quem
/// cuida do `zap serve` precisa reiniciá-lo.
fn trocar_papel(
    raiz: &Path,
    nome: &str,
    anterior: Option<&[u8]>,
    args: &ArgsContas,
    ctx: &mut Contexto<'_>,
) -> Result<(), ErroCli> {
    if args.sem_servico {
        writeln!(
            ctx.erro,
            "reinicie o zap serve da conta {nome} para o papel novo valer"
        )?;
        return Ok(());
    }
    reiniciar(raiz, nome, anterior, ctx)
}

/// Reinicia o serviço da conta, que decide o papel ao subir, e espera ele atender de novo. Se o
/// systemd recusa, o `conta.toml` volta ao `anterior` (ausente quando `None`): o serviço segue com
/// o papel de antes e repetir o comando tenta de novo.
fn reiniciar(
    raiz: &Path,
    nome: &str,
    anterior: Option<&[u8]>,
    ctx: &mut Contexto<'_>,
) -> Result<(), ErroCli> {
    let unidade = unidade(nome);
    if let Err(erro) = (ctx.systemctl)(&["restart", &unidade]) {
        let desfeito = restaurar_conta(raiz, nome, anterior);
        let situacao = if desfeito.is_ok() {
            "a conta ficou como estava"
        } else {
            "e o conta.toml não pôde voltar ao que era"
        };
        return Err(ErroCli::Mensagem(format!(
            "não foi possível reiniciar o serviço {unidade}: {erro}; {situacao}"
        )));
    }
    ctx.socket
        .estado(&caminhos_conta(raiz, nome)?.socket, ESPERA_SERVICO)
        .map_err(|erro| {
            ErroCli::Mensagem(format!(
                "o serviço {unidade} não respondeu depois do reinício ({erro}); a mudança da \
                 conta já está gravada"
            ))
        })?;
    Ok(())
}

/// A unit do serviço da conta.
fn unidade(nome: &str) -> String {
    format!("zap@{nome}.service")
}

/// `systemctl --user` com os `argumentos`; a falha vem com o texto dele.
///
/// # Errors
///
/// O `systemctl` que não roda ou sai com falha.
#[cfg(not(windows))]
pub(crate) fn systemctl(argumentos: &[&str]) -> Result<(), String> {
    let saida = std::process::Command::new("systemctl")
        .arg("--user")
        .args(argumentos)
        .output()
        .map_err(|erro| erro.to_string())?;
    if saida.status.success() {
        Ok(())
    } else {
        Err(String::from_utf8_lossy(&saida.stderr).trim().to_owned())
    }
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::path::PathBuf;

    use zap_api::EstadoPareamento;
    use zap_regras::agente::Politica;

    use super::*;
    use crate::testes::{Execucao, SocketFalso, rodar_com_systemctl};

    struct Ambiente {
        dados: tempfile::TempDir,
        chamadas: RefCell<Vec<String>>,
        /// A cada chamada ao systemd, se a conta dela já tinha o `conta.toml`.
        com_marca: RefCell<Vec<bool>>,
        socket: SocketFalso,
        falha: Option<&'static str>,
    }

    impl Ambiente {
        fn novo(estado: EstadoConexao) -> Self {
            Self {
                dados: tempfile::tempdir().expect("pasta"),
                chamadas: RefCell::default(),
                com_marca: RefCell::default(),
                socket: SocketFalso {
                    estado,
                    ..SocketFalso::default()
                },
                falha: None,
            }
        }

        fn conta(&self, nome: &str) -> PathBuf {
            self.dados.path().join("zap").join("contas").join(nome)
        }

        fn rodar(&self, argumentos: &[&str]) -> Execucao {
            let dados = self.dados.path().to_str().expect("UTF-8");
            rodar_com_systemctl(
                argumentos,
                &[("XDG_DATA_HOME", dados)],
                &self.socket,
                &|argumentos| {
                    self.chamadas.borrow_mut().push(argumentos.join(" "));
                    if let Some(conta) = argumentos
                        .last()
                        .and_then(|u| u.strip_prefix("zap@")?.strip_suffix(".service"))
                    {
                        self.com_marca
                            .borrow_mut()
                            .push(self.conta(conta).join("conta.toml").exists());
                    }
                    self.falha.map_or(Ok(()), |erro| Err(erro.to_owned()))
                },
            )
        }

        /// A política gravada no `conta.toml` da conta.
        fn politica(&self, nome: &str) -> Option<Politica> {
            zap_sock::ler_conta(&self.dados.path().join("zap"), nome).expect("conta.toml")
        }
    }

    const DONO: &str = "5511900000001";
    const DONO_JID: &str = "5511900000001@s.whatsapp.net";
    const AUTORIZADO: &str = "5511900000002@s.whatsapp.net";
    const GRUPO: &str = "120363000000000077@g.us";

    fn sem_sessao() -> EstadoConexao {
        EstadoConexao {
            pareamento: Some(EstadoPareamento::default()),
            ..EstadoConexao::default()
        }
    }

    fn conectada() -> EstadoConexao {
        EstadoConexao {
            conectado: true,
            ..EstadoConexao::default()
        }
    }

    #[test]
    fn adicionar_cria_a_proxima_conta_e_liga_o_servico_dela() {
        let a = Ambiente::novo(sem_sessao());
        let primeira = a.rodar(&["contas", "adicionar"]);
        assert_eq!((primeira.codigo, primeira.saida.as_str()), (0, "conta-2\n"));
        assert_eq!(a.rodar(&["contas", "adicionar", "loja"]).saida, "loja\n");
        assert!(a.conta("conta-2").is_dir() && a.conta("loja").is_dir());
        assert_eq!(
            *a.chamadas.borrow(),
            [
                "enable --now zap@conta-2.service",
                "enable --now zap@loja.service"
            ]
        );
    }

    #[test]
    fn conta_repetida_ou_com_nome_invalido_nao_chega_ao_systemd() {
        let a = Ambiente::novo(sem_sessao());
        fs::create_dir_all(a.conta("loja")).expect("pasta");
        for nome in ["loja", "pessoal", "../x"] {
            assert_eq!(a.rodar(&["contas", "adicionar", nome]).codigo, 1, "{nome}");
        }
        assert!(a.chamadas.borrow().is_empty());
    }

    #[test]
    fn servico_que_nao_liga_nao_deixa_a_conta_criada() {
        let mut a = Ambiente::novo(sem_sessao());
        a.falha = Some("unit não encontrada");
        let r = a.rodar(&["contas", "adicionar"]);
        assert_eq!(r.codigo, 1);
        assert!(r.erro.contains("unit não encontrada"), "{r:?}");
        assert!(!a.conta("conta-2").exists());
    }

    #[test]
    fn remover_desliga_o_servico_e_apaga_a_pasta() {
        let a = Ambiente::novo(sem_sessao());
        fs::create_dir_all(a.conta("loja").join("midia")).expect("pasta");
        assert_eq!(a.rodar(&["contas", "remover", "loja"]).codigo, 0);
        assert!(!a.conta("loja").exists());
        assert_eq!(*a.chamadas.borrow(), ["disable --now zap@loja.service"]);
    }

    #[test]
    fn conta_conectada_ou_sem_resposta_so_sai_com_forcar() {
        let mut a = Ambiente::novo(conectada());
        fs::create_dir_all(a.conta("loja")).expect("pasta");
        assert_eq!(a.rodar(&["contas", "remover", "loja"]).codigo, 1);
        a.socket.fora = true;
        assert_eq!(a.rodar(&["contas", "remover", "loja"]).codigo, 1);
        assert!(a.conta("loja").is_dir() && a.chamadas.borrow().is_empty());
        assert_eq!(
            a.rodar(&["contas", "remover", "loja", "--forcar"]).codigo,
            0
        );
        assert!(!a.conta("loja").exists());
    }

    #[test]
    fn remover_recusa_a_pessoal_e_a_que_nao_existe() {
        let a = Ambiente::novo(sem_sessao());
        fs::create_dir_all(a.dados.path().join("zap")).expect("pasta");
        for nome in ["pessoal", "loja", "../zap"] {
            assert_eq!(
                a.rodar(&["contas", "remover", nome, "--forcar"]).codigo,
                1,
                "{nome}"
            );
        }
        assert!(a.dados.path().join("zap").is_dir() && a.chamadas.borrow().is_empty());
    }

    #[test]
    fn listar_mostra_a_situacao_de_cada_conta() {
        let a = Ambiente::novo(conectada());
        fs::create_dir_all(a.conta("loja")).expect("pasta");
        let r = a.rodar(&["contas"]);
        assert_eq!(r.saida, "pessoal\tconectada\nloja\tconectada\n");
    }

    #[test]
    fn listar_marca_as_contas_de_agente() {
        let a = Ambiente::novo(conectada());
        fs::create_dir_all(a.conta("loja")).expect("pasta");
        assert_eq!(
            a.rodar(&["contas", "adicionar", "bot", "--agente", "--dono", DONO])
                .codigo,
            0
        );
        let r = a.rodar(&["contas"]);
        assert_eq!(
            r.saida,
            "pessoal\tconectada\nbot\tconectada\tagente\nloja\tconectada\n"
        );
    }

    #[test]
    fn adicionar_conta_de_agente_grava_a_marca_antes_de_ligar_o_servico() {
        let a = Ambiente::novo(sem_sessao());
        let r = a.rodar(&["contas", "adicionar", "bot", "--agente", "--dono", DONO]);
        assert_eq!((r.codigo, r.saida.as_str()), (0, "bot\n"), "{r:?}");
        assert_eq!(*a.chamadas.borrow(), ["enable --now zap@bot.service"]);
        assert_eq!(*a.com_marca.borrow(), [true], "o serviço subiu sem a marca");
        let politica = a.politica("bot").expect("conta de agente");
        assert_eq!(politica.dono(), DONO_JID);
    }

    #[test]
    fn adicionar_conta_de_agente_sem_dono_ou_com_servico_que_nao_liga_nao_deixa_nada() {
        let mut a = Ambiente::novo(sem_sessao());
        let r = a.rodar(&["contas", "adicionar", "bot", "--agente"]);
        assert_eq!(r.codigo, 1, "{r:?}");
        assert!(r.erro.contains("--dono"), "{r:?}");
        assert!(!a.conta("bot").exists() && a.chamadas.borrow().is_empty());

        a.falha = Some("unit não encontrada");
        let r = a.rodar(&["contas", "adicionar", "bot", "--agente", "--dono", DONO]);
        assert_eq!(r.codigo, 1, "{r:?}");
        assert!(!a.conta("bot").exists(), "a conta ficou criada");
    }

    /// A conta de agente que o Hangar supervisiona: pasta própria, sem unit do systemd.
    #[test]
    fn adicionar_com_data_e_sem_servico_cria_a_conta_de_agente_sem_unidade() {
        let a = Ambiente::novo(sem_sessao());
        let outra = tempfile::tempdir().expect("pasta");
        let data = outra.path().to_str().expect("UTF-8");

        let r = a.rodar(&[
            "contas", "adicionar", "bot", "--agente", "--dono", DONO, "--sem-servico", "--data",
            data,
        ]);

        assert_eq!((r.codigo, r.saida.as_str()), (0, "bot\n"), "{r:?}");
        assert!(a.chamadas.borrow().is_empty(), "{:?}", a.chamadas.borrow());
        let conta = fs::read_to_string(outra.path().join("contas/bot/conta.toml")).expect("marca");
        assert!(conta.contains("tipo = \"agente\""), "{conta}");
        assert!(!a.conta("bot").exists(), "a conta foi para a pasta padrão");
        let lista = a.rodar(&["contas", "--data", data]);
        assert!(lista.saida.contains("bot\t"), "{lista:?}");
    }

    /// As units usam a pasta padrão: com outra pasta, mexer nelas atingiria a conta de mesmo nome
    /// da instalação da pessoa.
    #[test]
    fn data_sem_sem_servico_nao_chega_ao_systemd() {
        let a = Ambiente::novo(sem_sessao());
        let outra = tempfile::tempdir().expect("pasta");
        fs::create_dir_all(outra.path().join("contas/loja")).expect("pasta");
        let data = outra.path().to_str().expect("UTF-8");

        for argumentos in [
            &["contas", "adicionar", "bot", "--data", data][..],
            &["contas", "remover", "loja", "--data", data],
            &["contas", "agente", "loja", "--dono", DONO, "--data", data],
        ] {
            let r = a.rodar(argumentos);
            assert_eq!(r.codigo, 1, "{argumentos:?}: {r:?}");
            assert!(r.erro.contains("--sem-servico"), "{argumentos:?}: {r:?}");
        }
        assert!(a.chamadas.borrow().is_empty(), "{:?}", a.chamadas.borrow());

        let r = a.rodar(&[
            "contas", "agente", "loja", "--dono", DONO, "--data", data, "--sem-servico",
        ]);
        assert_eq!(r.codigo, 0, "{r:?}");
        assert!(r.erro.contains("reinicie o zap serve"), "{r:?}");

        let r = a.rodar(&["contas", "remover", "loja", "--data", data, "--sem-servico"]);
        assert_eq!(r.codigo, 0, "{r:?}");
        assert!(!outra.path().join("contas/loja").exists());
        assert!(a.chamadas.borrow().is_empty(), "{:?}", a.chamadas.borrow());
    }

    #[test]
    fn agente_marca_a_conta_e_reinicia_o_servico_so_ao_marcar() {
        let a = Ambiente::novo(conectada());
        fs::create_dir_all(a.conta("loja")).expect("pasta");
        let r = a.rodar(&[
            "contas",
            "agente",
            "loja",
            "--dono",
            DONO,
            "--autorizados",
            AUTORIZADO,
            "--grupos",
            GRUPO,
        ]);
        assert_eq!(r.codigo, 0, "{r:?}");
        let politica = a.politica("loja").expect("conta de agente");
        assert_eq!(politica.dono(), DONO_JID);
        assert_eq!(politica.autorizados(), [DONO_JID, AUTORIZADO]);
        assert_eq!(politica.grupos(), [GRUPO]);
        assert_eq!(*a.chamadas.borrow(), ["restart zap@loja.service"]);

        // Já marcada: muda só o informado e o serviço relê o arquivo sozinho.
        let r = a.rodar(&["contas", "agente", "loja", "--grupos", ""]);
        assert_eq!(r.codigo, 0, "{r:?}");
        let politica = a.politica("loja").expect("conta de agente");
        assert_eq!(politica.autorizados(), [DONO_JID, AUTORIZADO]);
        assert!(politica.grupos().is_empty());
        assert_eq!(a.chamadas.borrow().len(), 1, "reiniciou sem precisar");
    }

    #[test]
    fn agente_com_dono_novo_nao_mantem_o_antigo_autorizado() {
        let a = Ambiente::novo(conectada());
        fs::create_dir_all(a.conta("loja")).expect("pasta");
        a.rodar(&["contas", "agente", "loja", "--dono", DONO]);
        let r = a.rodar(&["contas", "agente", "loja", "--dono", AUTORIZADO]);
        assert_eq!(r.codigo, 0, "{r:?}");
        let politica = a.politica("loja").expect("conta de agente");
        assert_eq!(politica.autorizados(), [AUTORIZADO]);
    }

    #[test]
    fn agente_sem_opcoes_mostra_a_politica() {
        let a = Ambiente::novo(conectada());
        fs::create_dir_all(a.conta("loja")).expect("pasta");
        assert_eq!(
            a.rodar(&["contas", "agente", "loja"]).saida,
            "conta comum\n"
        );
        a.rodar(&[
            "contas", "agente", "loja", "--dono", DONO, "--grupos", GRUPO,
        ]);
        let r = a.rodar(&["contas", "agente", "loja"]);
        assert_eq!(
            r.saida,
            format!("conta de agente\ndono\t{DONO_JID}\nautorizados\t\ngrupos\t{GRUPO}\n")
        );
    }

    #[test]
    fn agente_desmarcar_apaga_a_marca_e_reinicia() {
        let a = Ambiente::novo(conectada());
        fs::create_dir_all(a.conta("loja")).expect("pasta");
        a.rodar(&["contas", "agente", "loja", "--dono", DONO]);
        let r = a.rodar(&["contas", "agente", "loja", "--desmarcar"]);
        assert_eq!(r.codigo, 0, "{r:?}");
        assert_eq!(a.politica("loja"), None);
        assert_eq!(
            *a.chamadas.borrow(),
            ["restart zap@loja.service", "restart zap@loja.service"]
        );
    }

    #[test]
    fn agente_recusa_a_principal_e_a_conta_que_nao_existe() {
        let a = Ambiente::novo(conectada());
        fs::create_dir_all(a.dados.path().join("zap")).expect("pasta");
        for nome in ["pessoal", "loja", "../zap"] {
            let r = a.rodar(&["contas", "agente", nome, "--dono", DONO]);
            assert_eq!(r.codigo, 1, "{nome}: {r:?}");
        }
        assert!(a.chamadas.borrow().is_empty());
        assert!(!a.dados.path().join("zap").join("conta.toml").exists());
    }

    #[test]
    fn agente_com_reinicio_que_falha_desfaz_a_marca_e_a_repeticao_reinicia() {
        let mut a = Ambiente::novo(conectada());
        fs::create_dir_all(a.conta("loja")).expect("pasta");
        a.falha = Some("unit parada");
        let r = a.rodar(&["contas", "agente", "loja", "--dono", DONO]);
        assert_eq!(r.codigo, 1, "{r:?}");
        assert_eq!(
            a.politica("loja"),
            None,
            "a marca ficou sem o serviço saber"
        );

        a.falha = None;
        assert_eq!(
            a.rodar(&["contas", "agente", "loja", "--dono", DONO])
                .codigo,
            0
        );
        a.falha = Some("unit parada");
        let r = a.rodar(&["contas", "agente", "loja", "--desmarcar"]);
        assert_eq!(r.codigo, 1, "{r:?}");
        assert!(
            a.politica("loja").is_some(),
            "a marca saiu sem o serviço saber"
        );
        assert_eq!(
            *a.chamadas.borrow(),
            ["restart zap@loja.service"; 3],
            "a repetição não reiniciou"
        );
    }

    #[test]
    fn agente_com_conta_toml_invalido_desmarca_e_regrava() {
        let a = Ambiente::novo(conectada());
        fs::create_dir_all(a.conta("loja")).expect("pasta");
        fs::write(
            a.conta("loja").join("conta.toml"),
            "tipo = \"agente\"\nx = 1\n",
        )
        .expect("arquivo inválido");
        let r = a.rodar(&["contas", "agente", "loja", "--dono", DONO]);
        assert_eq!(r.codigo, 0, "{r:?}");
        assert_eq!(a.politica("loja").expect("regravada").dono(), DONO_JID);
        fs::write(a.conta("loja").join("conta.toml"), "x = 1\n").expect("arquivo inválido");
        let r = a.rodar(&["contas", "agente", "loja", "--desmarcar"]);
        assert_eq!(r.codigo, 0, "{r:?}");
        assert!(!a.conta("loja").join("conta.toml").exists());
    }

    #[test]
    fn opcoes_de_agente_sem_efeito_sao_recusadas() {
        let a = Ambiente::novo(conectada());
        fs::create_dir_all(a.conta("loja")).expect("pasta");
        for argumentos in [
            &["contas", "adicionar", "bot", "--dono", DONO][..],
            &["contas", "adicionar", "bot", "--grupos", GRUPO][..],
            &["contas", "agente", "loja", "--desmarcar", "--dono", DONO][..],
        ] {
            let r = a.rodar(argumentos);
            assert_eq!(r.codigo, 1, "{argumentos:?}: {r:?}");
        }
        assert!(!a.conta("bot").exists() && a.chamadas.borrow().is_empty());
    }

    #[test]
    fn listar_aponta_a_conta_de_agente_com_conta_toml_invalido() {
        let a = Ambiente::novo(conectada());
        fs::create_dir_all(a.conta("loja")).expect("pasta");
        fs::write(a.conta("loja").join("conta.toml"), "x = 1\n").expect("arquivo inválido");
        let r = a.rodar(&["contas"]);
        assert_eq!(
            r.saida,
            "pessoal\tconectada\nloja\tconectada\tagente (conta.toml inválido)\n"
        );
    }
}
