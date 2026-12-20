//! `zap serve`: o serviço de uma conta. Liga o motor ao `zap-servico` e atende no socket da
//! conta até SIGINT ou SIGTERM.
//!
//! A ordem: a pasta e a trava (`zap.lock`), o histórico (convertido aqui, e só aqui, quando ainda
//! está em claro), o motor (ou, sem sessão, a conexão da conta), o gravador, as ações, a
//! automação, a agenda (conta principal) ou o perfil e a ponte de agente (conta marcada como de
//! agente pelo `conta.toml`), e o socket.

use std::future::Future;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use clap::Parser;
use tokio::sync::oneshot;
use tokio::task::JoinSet;

use zap_api::{Agendamento, Evento, PedidoEnvio};
use zap_historico::{Chave, converter_se_em_claro};
use zap_motor::{ErroInicio, apagar_sessao};
use zap_motor_contrato::async_trait;
use zap_regras::contas;
use zap_servico::{
    Acoes, Agendador, Agente, Api, AutomacaoConversas, Chamadas, Conexao, Configuracao, Conta,
    ContasDeAgente, Encerramento, EnvioAgendado, ErroAcao, Escuta, ExtensaoAcoes, ExtensaoAgente,
    ExtensaoGravacao, FontePolitica, Fotos, Gravador, Midias, Papel, PerfilAgentes, PontaAudio,
    PonteChamadas, Publicador, RelogioSistema, Servico, Servidor, Trava, travar_instancia,
};
use zap_sock::{Cliente, ErroSock, LeituraConta};

use crate::audio::AudioDoSistema;
use crate::cli::{Contexto, ErroCli, ErroDeFlag, analisar};
use crate::conexao::{Abertura, Conectada, conectar};
use crate::motor::{FabricaMotor, WhatsApp};
use crate::pareamento::{MAXIMO_HISTORICO, SILENCIO_HISTORICO};
use crate::pastas::{Caminhos, caminhos_conta, garantir_pasta, pastas};
use crate::ponte::Ponte;

/// `zap serve`: conecta a conta, grava o histórico e atende a API local no socket da conta.
#[derive(Debug, Parser)]
struct ArgsServe {
    /// Pasta de dados.
    #[arg(long, allow_hyphen_values = true)]
    data: Option<PathBuf>,
    /// Conta conectada: pessoal, agentes ou outra do `zap contas`.
    #[arg(long, default_value = "pessoal", allow_hyphen_values = true)]
    conta: String,
}

/// O que o `serve` precisa, já resolvido das flags e do ambiente.
#[derive(Debug, Clone)]
pub(crate) struct Opcoes {
    /// A pasta de dados (a da conta pessoal).
    pub(crate) raiz: PathBuf,
    pub(crate) conta: String,
    /// O arquivo da chave do histórico.
    pub(crate) chave: PathBuf,
    /// O `config.toml`.
    pub(crate) config: PathBuf,
}

/// Quanto o fim do comando espera as tarefas de fundo, depois que o serviço parou: o envio de um
/// agendamento pela conta dos agentes pode ficar até 195 s no socket dela, e o systemd mata o
/// processo aos 90 s. Envio cortado no meio já é incerto, e a agenda não o repete.
const PRAZO_ENCERRAMENTO: Duration = Duration::from_secs(10);

/// Quanto o fim do serviço espera a chamada em andamento acabar registrada.
const PRAZO_CHAMADA_NO_FIM: Duration = Duration::from_secs(3);

/// O envio dos agendamentos da conta dos agentes pelo socket dela, a partir da agenda da conta
/// pessoal.
struct EnvioAgentes {
    socket: PathBuf,
}

/// As contas de agente da pasta de dados, lidas do `conta.toml` de cada uma a cada consulta. A
/// conta de arquivo inválido fica de fora, com um aviso, sem derrubar a agenda das outras.
struct ContasNaPasta {
    raiz: PathBuf,
}

#[async_trait]
impl ContasDeAgente for ContasNaPasta {
    async fn nomes(&self) -> Vec<String> {
        let raiz = self.raiz.clone();
        let lidas = tokio::task::spawn_blocking(move || zap_sock::papeis_das_contas(&raiz))
            .await
            .map_err(|erro| erro.to_string())
            .and_then(|lidas| lidas.map_err(|erro| erro.to_string()));
        match lidas {
            Ok(contas) => contas
                .into_iter()
                .filter_map(|(nome, lida)| e_agente(&nome, lida).then_some(nome))
                .collect(),
            Err(erro) => {
                log::warn!("contas de agente indisponíveis: {erro}");
                Vec::new()
            }
        }
    }

    async fn envio(&self, nome: &str) -> Option<Arc<dyn EnvioAgendado>> {
        let (raiz, conta) = (self.raiz.clone(), nome.to_owned());
        let lida = tokio::task::spawn_blocking(move || zap_sock::ler_conta(&raiz, &conta))
            .await
            .ok()?;
        if !e_agente(nome, lida) {
            return None;
        }
        let socket = caminhos_conta(&self.raiz, nome).ok()?.socket;
        Some(Arc::new(EnvioAgentes { socket }))
    }
}

/// Se a leitura do `conta.toml` de `nome` diz que ela é conta de agente; o arquivo inválido vai
/// ao log e conta como não.
fn e_agente(nome: &str, lida: LeituraConta) -> bool {
    lida.inspect_err(|erro| log::warn!("conta {nome} fora da agenda: {erro}"))
        .is_ok_and(|politica| politica.is_some())
}

/// `zap serve [--conta <conta>]`.
///
/// # Errors
///
/// Os de [`servir`].
pub(crate) fn comando(argumentos: &[String], ctx: &mut Contexto<'_>) -> Result<(), ErroCli> {
    let args: ArgsServe = analisar("serve", argumentos, ErroDeFlag::Sair, ctx)?;
    let pastas = pastas(args.data, ctx.ambiente);
    let opcoes = Opcoes {
        raiz: pastas.raiz,
        conta: args.conta,
        chave: pastas.chave,
        config: pastas.config,
    };
    // A conta removida enquanto o vigia a subia: a pasta não volta vazia.
    #[cfg(windows)]
    if (ctx.ambiente)(crate::servicos::VARIAVEL_VIGIA).is_some()
        && !caminhos_conta(&opcoes.raiz, &opcoes.conta)?.pasta.is_dir()
    {
        return Err(ErroCli::Mensagem(format!(
            "a conta {} foi removida",
            opcoes.conta
        )));
    }
    executar_no_runtime(async {
        let parada = sinal_de_parada()?;
        servir(&opcoes, &WhatsApp::default(), parada, || ()).await
    })
}

/// Roda `tarefa` num runtime multi-thread do tokio e, no fim, espera as tarefas que sobraram só
/// até [`PRAZO_ENCERRAMENTO`].
///
/// # Errors
///
/// Os da `tarefa` e a falha ao criar o runtime.
pub(crate) fn executar_no_runtime(
    tarefa: impl Future<Output = Result<(), ErroCli>>,
) -> Result<(), ErroCli> {
    executar_com_prazo(PRAZO_ENCERRAMENTO, tarefa)
}

/// [`executar_no_runtime`] com o `prazo` de encerramento.
fn executar_com_prazo(
    prazo: Duration,
    tarefa: impl Future<Output = Result<(), ErroCli>>,
) -> Result<(), ErroCli> {
    let runtime = tokio::runtime::Builder::new_multi_thread()
        .enable_all()
        .build()?;
    let resultado = runtime.block_on(tarefa);
    runtime.shutdown_timeout(prazo);
    resultado
}

/// Roda o serviço da conta até `parada` (SIGINT ou SIGTERM), a troca da sessão por outra ou a
/// queda do socket; `pronto` roda quando o socket já atende. Sem sessão, e também quando o
/// celular desconecta a conta, o socket atende a conexão pela interface e depois o serviço.
///
/// # Errors
///
/// Conta desconhecida, outra instância na pasta, chave ou histórico ilegível, falha na conversão
/// do banco em claro, sessão que não abre ou que não pôde ser apagada, socket ocupado e o fim da sessão ([`ErroCli::Encerramento`]).
pub(crate) async fn servir(
    opcoes: &Opcoes,
    fabrica: &dyn FabricaMotor,
    parada: impl Future<Output = ()>,
    pronto: impl FnOnce(),
) -> Result<(), ErroCli> {
    let config = Configuracao::ler(&opcoes.config)?;
    let caminhos = caminhos_conta(&opcoes.raiz, &opcoes.conta)?;
    garantir_pasta(&caminhos.pasta)?;
    let trava = travar_instancia(&caminhos.pasta)?;
    // No Windows o vigia pede o encerramento ordenado pelo arquivo `zap.parar` (não há SIGTERM).
    #[cfg(windows)]
    let parada = {
        crate::servicos::conferir_ligada(&caminhos.pasta)?;
        crate::servicos::gravar_pid(&caminhos.pasta)?;
        let pedido = crate::servicos::parada(&caminhos.pasta)?;
        async move {
            tokio::select! {
                () = parada => {}
                () = pedido => {}
            }
        }
    };
    let chave = Chave::carregar_ou_criar(&opcoes.chave, &caminhos.historico)?;
    if converter_se_em_claro(&caminhos.historico, &chave)? {
        log::info!(
            "histórico convertido para cifrado; o original ficou em {}.pre-rust",
            caminhos.historico.display()
        );
    }
    let abertura = Abertura {
        fabrica,
        pasta: &caminhos.pasta,
        chave: &chave,
    };
    let mut parada = std::pin::pin!(parada);
    let mut pronto = Some(pronto);
    let mut avisar = || {
        if let Some(pronto) = pronto.take() {
            pronto();
        }
    };
    let mut desconectada = false;
    let resultado = loop {
        let aberta = abrir(
            &abertura,
            &caminhos,
            &trava,
            desconectada,
            &mut parada,
            &mut avisar,
        );
        let aberta = match aberta.await {
            Ok(Some(aberta)) => aberta,
            Ok(None) => break Ok(()),
            Err(erro) => break Err(erro),
        };
        let resultado = match Servico::abrir(
            aberta.conta.motor,
            &caminhos.historico,
            &chave,
            Publicador::default(),
            Arc::new(RelogioSistema::novo(config.fuso.clone())),
        ) {
            Ok(servico) => {
                let montada = Montada {
                    servico,
                    ponte: &aberta.conta.ponte,
                    nova: aberta.nova,
                };
                conectado(opcoes, &caminhos, &trava, montada, &mut parada, &mut avisar).await
            }
            Err(erro) => Err(erro.into()),
        };
        // A sessão revogada (pelo celular ou pelo logout da API) sai, e a interface conecta outra.
        match resultado {
            Err(ErroCli::Encerramento(Encerramento::Desvinculado)) => {
                log::warn!(
                    "a conta foi desconectada pelo celular; conecte de novo pela janela do zap"
                );
                desconectada = true;
            }
            Err(ErroCli::Encerramento(Encerramento::Desconectada)) => {
                log::info!("a conta foi desconectada pela API; conecte de novo pela janela do zap");
                desconectada = false;
            }
            _ => break resultado,
        }
        if let Err(erro) = esquecer_sessao(fabrica, &caminhos.pasta).await {
            break Err(erro);
        }
    };
    fabrica.desconectar().await;
    drop(trava);
    resultado
}

/// A conta com sessão, pronta para o serviço.
struct Aberta {
    conta: Conectada,
    /// O celular acabou de aceitar a conta, e o histórico ainda vai chegar.
    nova: bool,
}

/// Abre o motor da conta; sem sessão, atende a conexão pela interface até o celular aceitar.
/// `None` quando a `parada` chega antes.
async fn abrir(
    abertura: &Abertura<'_>,
    caminhos: &Caminhos,
    trava: &Trava,
    desconectada: bool,
    parada: impl Future<Output = ()>,
    avisar: impl FnOnce(),
) -> Result<Option<Aberta>, ErroCli> {
    let ponte = Arc::new(Ponte::nova());
    match abertura
        .fabrica
        .iniciar_pareado(abertura.pasta, abertura.chave, ponte.clone())
        .await
    {
        Ok(motor) => {
            return Ok(Some(Aberta {
                conta: Conectada { motor, ponte },
                nova: false,
            }));
        }
        Err(ErroCli::Inicio(ErroInicio::SemSessao)) => {}
        Err(erro) => return Err(erro),
    }
    let (conexao, pedidos) = Conexao::nova(desconectada);
    let escuta = Escuta::abrir(&caminhos.socket, trava).await?;
    let (parar, encerrar) = oneshot::channel::<()>();
    let mut servindo = tokio::spawn(Servidor::de_conexao(conexao.clone()).servir(
        escuta,
        async move {
            let _ = encerrar.await;
        },
    ));
    log::info!(
        "conta sem sessão: conecte pela janela do zap; socket {}",
        caminhos.socket.display()
    );
    avisar();
    let relogio = RelogioSistema::default();
    let conta = tokio::select! {
        conta = conectar(abertura, &conexao, pedidos, &relogio) => Some(conta),
        () = parada => None,
        servido = &mut servindo => return servido_ou_panico(servido).map(|()| None),
    };
    conexao.encerrar();
    let _ = parar.send(());
    servido_ou_panico(servindo.await)?;
    Ok(conta.map(|conta| Aberta { conta, nova: true }))
}

/// Desconecta o motor e apaga a sessão que o celular revogou (o 401): com ela na pasta, a conta
/// não parearia de novo.
async fn esquecer_sessao(fabrica: &dyn FabricaMotor, pasta: &Path) -> Result<(), ErroCli> {
    fabrica.desconectar().await;
    apagar_sessao(pasta).map_err(|erro| {
        ErroCli::Mensagem(format!(
            "não apagou a sessão desvinculada em {}: {erro}",
            pasta.display()
        ))
    })
}

/// O serviço sobre o motor aberto, com a ponte que entrega os eventos dele.
struct Montada<'a> {
    servico: Servico,
    ponte: &'a Ponte,
    /// A conta acabou de conectar: o serviço avisa enquanto o histórico chega.
    nova: bool,
}

/// O serviço sobre o motor aberto, até o encerramento.
async fn conectado(
    opcoes: &Opcoes,
    caminhos: &Caminhos,
    trava: &Trava,
    montada: Montada<'_>,
    parada: impl Future<Output = ()>,
    pronto: impl FnOnce(),
) -> Result<(), ErroCli> {
    let mut tarefas = JoinSet::new();
    let montagem = montar(opcoes, caminhos, montada, &mut tarefas).await?;
    let resultado = atender(caminhos, trava, montagem, parada, pronto).await;
    tarefas.shutdown().await;
    resultado
}

/// O servidor da conta e o gravador, com as tarefas de fundo já soltas em `tarefas`.
struct Montagem {
    servidor: Servidor,
    gravador: Gravador,
    chamadas: Chamadas,
    /// A ponte de áudio da conta de agente.
    ponte_audio: Option<PonteChamadas>,
}

/// Monta o gravador (ligado à ponte), as ações, a automação e as rotas da conta.
async fn montar(
    opcoes: &Opcoes,
    caminhos: &Caminhos,
    montada: Montada<'_>,
    tarefas: &mut JoinSet<()>,
) -> Result<Montagem, ErroCli> {
    let Montada {
        servico,
        ponte,
        nova,
    } = montada;
    let pasta = &caminhos.pasta;
    let conta = papel_da_conta(opcoes)?;
    let agente = conta.papel() == Papel::Agente;
    let servico = if agente {
        servico.com_agente(FontePolitica::da_conta(&opcoes.raiz, conta.nome())?)
    } else {
        servico
    };
    let acoes_gravadas: Arc<dyn ExtensaoGravacao> = Arc::new(ExtensaoAcoes::nova(servico.clone()));
    let extensao: Arc<dyn ExtensaoGravacao> = if agente {
        Arc::new(ExtensaoAgente::nova(servico.clone(), acoes_gravadas))
    } else {
        acoes_gravadas
    };
    let gravador = Gravador::novo(servico.clone(), extensao);
    // A conta de agente fala pela ponte com o agente; a de pessoa, pela placa de som.
    let ponte_audio = agente.then(|| PonteChamadas::nova(servico.clone()));
    let ponta: Arc<dyn PontaAudio> = match &ponte_audio {
        Some(ponte_audio) => Arc::new(ponte_audio.clone()),
        None => Arc::new(AudioDoSistema::default()),
    };
    let chamadas = Chamadas::nova(servico.clone(), ponta);
    gravador.ligar_chamadas(chamadas.clone());
    ponte.ligar(gravador.clone());
    tarefas.spawn({
        let gravador = gravador.clone();
        async move { gravador.rodar().await }
    });
    let recebendo = Arc::new(AtomicBool::new(nova));
    if nova {
        tarefas.spawn(receber_historico(
            gravador.clone(),
            servico.eventos().clone(),
            recebendo.clone(),
        ));
    }

    let midias = Midias::nova(servico.clone(), pasta.join("midia"));
    let fotos = Fotos::nova(servico.clone(), pasta.join("fotos"));
    let acoes = Acoes::novo(servico.clone(), gravador.clone()).com_midias(midias.clone());
    acoes.carregar_modo_anonimo().await?;
    let automacao = AutomacaoConversas::nova(servico.clone(), acoes.clone());
    tarefas.spawn({
        let automacao = automacao.clone();
        async move { automacao.executar().await }
    });
    let api = Api::nova(
        servico.clone(),
        acoes.clone(),
        automacao,
        midias.clone(),
        fotos,
        conta.clone(),
        opcoes.raiz.clone(),
    )
    .com_historico_chegando(recebendo)
    .com_chamadas(chamadas.clone());
    let servidor = if agente {
        let perfil = PerfilAgentes::novo(servico.clone(), pasta.join("perfil-backups"));
        let mut rotas = Agente::novo(servico, acoes, midias, opcoes.raiz.clone(), conta.nome());
        if let Some(ponte_audio) = &ponte_audio {
            rotas = rotas.com_chamadas(chamadas.clone(), ponte_audio.clone());
        }
        Servidor::novo(api.com_perfil(perfil))
            .com_agente(rotas)
            .com_chamadas(chamadas.clone(), false)
    } else {
        let mut agenda = Agendador::novo(servico, Arc::new(acoes));
        if conta.papel() == Papel::Principal {
            // Os agendamentos das contas de agente ficam na principal e saem pelo socket de cada uma.
            agenda = agenda.com_agentes(Arc::new(ContasNaPasta {
                raiz: opcoes.raiz.clone(),
            }));
        }
        tarefas.spawn({
            let agenda = agenda.clone();
            async move { agenda.executar().await }
        });
        Servidor::novo(api.com_agenda(agenda)).com_chamadas(chamadas.clone(), true)
    };
    Ok(Montagem {
        servidor,
        gravador,
        chamadas,
        ponte_audio,
    })
}

/// A conta de `opcoes` com o papel dela: a pessoal é a principal; outra é de agente quando tem o
/// `conta.toml`.
fn papel_da_conta(opcoes: &Opcoes) -> Result<Conta, ErroCli> {
    let nome = opcoes.conta.as_str();
    if contas::e_principal(nome) {
        return Ok(Conta::principal());
    }
    let papel = if zap_sock::ler_conta(&opcoes.raiz, nome)?.is_some() {
        Papel::Agente
    } else {
        Papel::Comum
    };
    Ok(Conta::nova(nome, papel))
}

/// Espera o histórico da conta recém-conectada, completa os números que dependiam dele (como o
/// `zap pair`) e avisa a interface que acabou.
async fn receber_historico(gravador: Gravador, eventos: Publicador, recebendo: Arc<AtomicBool>) {
    let lotes = gravador
        .aguardar_historico(SILENCIO_HISTORICO, MAXIMO_HISTORICO)
        .await;
    gravador.concluir_pendentes().await;
    log::info!("histórico da conta nova recebido: {lotes} lotes");
    recebendo.store(false, Ordering::Relaxed);
    eventos.publicar(Evento::Recarregar);
}

/// Abre o socket e atende até a parada, o fim da sessão ou a queda do servidor; depois fecha o
/// socket.
async fn atender(
    caminhos: &Caminhos,
    trava: &Trava,
    montagem: Montagem,
    parada: impl Future<Output = ()>,
    pronto: impl FnOnce(),
) -> Result<(), ErroCli> {
    let Montagem {
        servidor,
        gravador,
        chamadas,
        ponte_audio,
    } = montagem;
    let escuta = Escuta::abrir(&caminhos.socket, trava).await?;
    let (parar, encerrar) = oneshot::channel::<()>();
    let mut servindo = tokio::spawn(servidor.servir(escuta, async move {
        let _ = encerrar.await;
    }));
    log::info!("zap serve rodando; socket {}", caminhos.socket.display());
    pronto();
    let resultado = tokio::select! {
        () = parada => {
            log::info!("encerrando");
            Ok(())
        }
        motivo = gravador.fim() => Err(ErroCli::Encerramento(motivo)),
        servido = &mut servindo => return servido_ou_panico(servido),
    };
    // Antes de fechar o socket: a chamada em andamento acaba registrada e o agente sabe do fim.
    if tokio::time::timeout(PRAZO_CHAMADA_NO_FIM, chamadas.encerrar())
        .await
        .is_err()
    {
        log::warn!("a chamada em andamento não acabou no prazo do encerramento");
    }
    if let Some(ponte_audio) = &ponte_audio {
        ponte_audio.fechar();
    }
    let _ = parar.send(());
    servido_ou_panico(servindo.await)?;
    resultado
}

/// O resultado da tarefa do servidor, repassando o pânico dela.
fn servido_ou_panico(
    servido: Result<std::io::Result<()>, tokio::task::JoinError>,
) -> Result<(), ErroCli> {
    match servido {
        Ok(resultado) => Ok(resultado?),
        Err(erro) => match erro.try_into_panic() {
            Ok(panico) => std::panic::resume_unwind(panico),
            Err(erro) => Err(ErroCli::Io(std::io::Error::other(erro))),
        },
    }
}

/// O primeiro de SIGINT e SIGTERM, com os dois já registrados na chamada.
///
/// # Errors
///
/// Quando o sinal não pode ser registrado.
#[cfg(unix)]
pub(crate) fn sinal_de_parada() -> std::io::Result<impl Future<Output = ()>> {
    use tokio::signal::unix::{SignalKind, signal};

    let mut interrupcao = signal(SignalKind::interrupt())?;
    let mut termino = signal(SignalKind::terminate())?;
    Ok(async move {
        tokio::select! {
            _ = interrupcao.recv() => {}
            _ = termino.recv() => {}
        }
    })
}

/// No Windows, o primeiro dos avisos do console: Ctrl+C, Ctrl+Break, janela fechada, saída da
/// sessão e desligamento.
///
/// # Errors
///
/// Quando o aviso não pode ser registrado.
#[cfg(windows)]
pub(crate) fn sinal_de_parada() -> std::io::Result<impl Future<Output = ()>> {
    use tokio::signal::windows::{ctrl_break, ctrl_c, ctrl_close, ctrl_logoff, ctrl_shutdown};

    let mut c = ctrl_c()?;
    let mut quebra = ctrl_break()?;
    let mut fechar = ctrl_close()?;
    let mut sair = ctrl_logoff()?;
    let mut desligar = ctrl_shutdown()?;
    Ok(async move {
        tokio::select! {
            _ = c.recv() => {}
            _ = quebra.recv() => {}
            _ = fechar.recv() => {}
            _ = sair.recv() => {}
            _ = desligar.recv() => {}
        }
    })
}

#[async_trait]
impl EnvioAgendado for EnvioAgentes {
    /// O `/status` do serviço dos agentes, sem esperar: desconectado ou fora do ar, o agendamento
    /// tenta de novo na rodada seguinte, sem gastar o prazo do envio.
    async fn conectada(&self) -> bool {
        let cliente = Cliente::new(&self.socket);
        matches!(
            tokio::task::spawn_blocking(move || cliente.status()).await,
            Ok(Ok(true))
        )
    }

    async fn enviar_agendado(&self, agendamento: &Agendamento) -> Result<String, ErroAcao> {
        let pedido = PedidoEnvio {
            para: agendamento.conversa.clone(),
            texto: agendamento.texto.clone(),
            tipo: agendamento.tipo.clone(),
            opcoes: agendamento.opcoes.clone(),
            multipla: agendamento.multipla,
            origem: "agendamento".to_owned(),
            ..PedidoEnvio::default()
        };
        let cliente = Cliente::new(&self.socket);
        let resultado = tokio::task::spawn_blocking(move || cliente.enviar(&pedido))
            .await
            .map_err(|erro| ErroAcao::EnvioIncerto(erro.to_string()))?;
        match resultado {
            Ok(resposta) => Ok(resposta.id),
            Err(erro @ ErroSock::EnvioIncerto(_)) => Err(ErroAcao::EnvioIncerto(erro.to_string())),
            Err(erro) => Err(ErroAcao::Invalido(erro.to_string())),
        }
    }
}

#[cfg(test)]
mod tests {
    use std::path::Path;
    use std::time::Duration;

    use axum::body::Body;
    use axum::http::{Request, StatusCode};
    use tokio::sync::oneshot;
    use tower::ServiceExt as _;

    use zap_api::{CodigoPareamento, CorpoTelefone, EstadoConexao, EstadoPareamento};
    use zap_motor_contrato::{EventoMotor, Motor, ReceptorEventos as _};
    use zap_regras::agente::Politica;
    use zap_sock::Cliente;

    use super::*;
    use crate::testes::FabricaFalsa;
    use zap_motor_falso::{LID_PROPRIO, MotorFalso, TELEFONE_PROPRIO};

    /// Teto das esperas pelo `serve` e pelo socket: só estoura se o código travar.
    const TETO: Duration = Duration::from_secs(30);

    /// O dono fictício das contas de agente dos testes.
    const DONO_FICTICIO: &str = "5511900000001@s.whatsapp.net";

    struct Ambiente {
        raiz: tempfile::TempDir,
        config: tempfile::TempDir,
    }

    impl Ambiente {
        fn novo() -> Self {
            Self {
                raiz: tempfile::tempdir().expect("pasta"),
                config: tempfile::tempdir().expect("config"),
            }
        }

        /// Grava o `conta.toml` que marca `conta` como de agente, com um dono fictício.
        fn marcar_agente(&self, conta: &str) {
            let politica = Politica::nova(DONO_FICTICIO, &[], &[]).expect("política");
            let pasta = caminhos_conta(self.raiz.path(), conta)
                .expect("caminhos")
                .pasta;
            garantir_pasta(&pasta).expect("pasta da conta");
            zap_sock::gravar_conta(self.raiz.path(), conta, &politica).expect("conta.toml");
        }

        fn opcoes(&self, conta: &str) -> Opcoes {
            Opcoes {
                raiz: self.raiz.path().to_path_buf(),
                conta: conta.to_owned(),
                chave: self.config.path().join("zap").join("chave"),
                config: self.config.path().join("zap").join("config.toml"),
            }
        }
    }

    async fn bloqueando<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
        tokio::task::spawn_blocking(f)
            .await
            .expect("tarefa do cliente")
    }

    /// O único teste com socket de verdade: o `serve` de uma conta de agente sobe com a ponte,
    /// responde `/status` pelo `zap-sock` e encerra no sinal, apagando o socket e desconectando o
    /// motor.
    #[tokio::test]
    async fn serve_sobe_responde_pelo_socket_e_encerra_no_sinal() {
        let a = Ambiente::novo();
        let fabrica = FabricaFalsa::nova(MotorFalso::default());
        let opcoes = a.opcoes("agentes");
        a.marcar_agente("agentes");
        let socket = a
            .raiz
            .path()
            .join("contas")
            .join("agentes")
            .join("zap.sock");
        let (sinal, parada) = oneshot::channel::<()>();
        let (avisar, pronto) = oneshot::channel::<()>();

        let cliente = Cliente::new(&socket).com_prazo(TETO);
        let pedidos = async move {
            tokio::time::timeout(TETO, pronto)
                .await
                .expect("o socket ficou pronto no teto")
                .expect("o serve avisa quando o socket atende");
            assert!(cliente.socket().exists(), "o socket está no disco");
            let status = bloqueando({
                let cliente = cliente.clone();
                move || cliente.status()
            })
            .await;
            let ponte =
                bloqueando(move || cliente.obter::<serde_json::Value>("/agente/configuracao"))
                    .await;
            sinal.send(()).expect("o serve espera o sinal");
            (status, ponte)
        };
        let servido = servir(
            &opcoes,
            &fabrica,
            async move {
                let _ = parada.await;
            },
            move || {
                let _ = avisar.send(());
            },
        );
        let (servido, (status, ponte)) = tokio::join!(servido, pedidos);

        servido.expect("o serve encerra sem erro no sinal");
        assert!(
            status.expect("status pelo socket"),
            "o motor falso está conectado"
        );
        let ponte = ponte.expect("as rotas da ponte de agente estão montadas");
        assert_eq!(
            ponte["dono"], DONO_FICTICIO,
            "a configuração vem do conta.toml"
        );
        assert!(!socket.exists(), "o socket sai do disco");
        assert!(fabrica.desconectado(), "o motor é desconectado");
        travar_instancia(&a.raiz.path().join("contas").join("agentes")).expect("a trava solta");
    }

    /// Consulta o estado até ele satisfazer `condicao`; entre a conexão e o serviço o socket
    /// fica um instante fora.
    async fn esperar_estado(
        cliente: &Cliente,
        condicao: impl Fn(&EstadoConexao) -> bool,
    ) -> EstadoConexao {
        let espera = async {
            loop {
                let cliente = cliente.clone();
                let estado =
                    bloqueando(move || cliente.obter::<EstadoConexao>("/api/estado")).await;
                if let Ok(estado) = estado
                    && condicao(&estado)
                {
                    return estado;
                }
                tokio::task::yield_now().await;
            }
        };
        tokio::time::timeout(TETO, espera).await.expect("no teto")
    }

    /// A conta sem sessão sobe atendendo a conexão; o código pedido pelo socket sai do motor, e o
    /// celular que aceita leva o mesmo motor ao serviço completo. Desconectada pelo celular, a
    /// conta volta à conexão.
    #[tokio::test]
    async fn conta_sem_sessao_conecta_pelo_socket_e_volta_a_esperar_se_o_celular_desconecta() {
        let a = Ambiente::novo();
        let fabrica = FabricaFalsa::pareando(Ok("ABCD-1234".to_owned()));
        let opcoes = a.opcoes("pessoal");
        let cliente = Cliente::new(a.raiz.path().join("zap.sock"))
            .com_prazo(TETO)
            .com_espera(TETO);
        let (sinal, parada) = oneshot::channel::<()>();
        let celular = async {
            let antes = esperar_estado(&cliente, |_| true).await;
            let codigo = bloqueando({
                let cliente = cliente.clone();
                move || {
                    cliente.postar::<_, CodigoPareamento>(
                        "/api/pareamento/codigo",
                        &CorpoTelefone {
                            telefone: "5511900000000".to_owned(),
                        },
                    )
                }
            })
            .await;
            let ponte = fabrica.ponte().await;
            ponte.receber(EventoMotor::PareamentoConcluido {
                jid: TELEFONE_PROPRIO.parse().expect("jid"),
                lid: LID_PROPRIO.parse().expect("lid"),
            });
            let conectada = esperar_estado(&cliente, |e| e.pareamento.is_none()).await;
            ponte.receber(EventoMotor::SessaoEncerrada {
                motivo: "401".to_owned(),
            });
            let depois = esperar_estado(&cliente, |e| e.pareamento.is_some()).await;
            sinal.send(()).expect("o serve espera o sinal");
            (antes, codigo, conectada, depois)
        };
        let servido = servir(
            &opcoes,
            &fabrica,
            async move {
                let _ = parada.await;
            },
            || (),
        );
        let (servido, (antes, codigo, conectada, depois)) = tokio::join!(servido, celular);

        servido.expect("encerra sem erro no sinal");
        assert_eq!(antes.pareamento, Some(EstadoPareamento::default()));
        assert_eq!(codigo.expect("código").codigo, "ABCD-1234");
        assert!(conectada.recebendo, "o histórico da conta nova vai chegar");
        assert!(depois.pareamento.expect("conexão").desconectada);
    }

    /// O logout pela API tira o aparelho do número e a conta volta a esperar a conexão, com o
    /// histórico e a chave no lugar; de novo, já sem sessão, o pedido responde 409.
    #[tokio::test]
    async fn desconectar_pela_api_volta_a_conta_para_a_conexao_e_mantem_o_historico() {
        let a = Ambiente::novo();
        let fabrica = FabricaFalsa::pareando(Ok("ABCD-1234".to_owned()));
        let opcoes = a.opcoes("pessoal");
        let cliente = Cliente::new(a.raiz.path().join("zap.sock"))
            .com_prazo(TETO)
            .com_espera(TETO);
        let desconectar = |cliente: &Cliente| {
            let cliente = cliente.clone();
            bloqueando(move || {
                cliente.postar::<_, serde_json::Value>("/api/desconectar", &serde_json::json!({}))
            })
        };
        let (sinal, parada) = oneshot::channel::<()>();
        let celular = async {
            esperar_estado(&cliente, |_| true).await;
            let codigo = bloqueando({
                let cliente = cliente.clone();
                move || {
                    cliente.postar::<_, CodigoPareamento>(
                        "/api/pareamento/codigo",
                        &CorpoTelefone {
                            telefone: "5511900000000".to_owned(),
                        },
                    )
                }
            })
            .await;
            codigo.expect("código");
            fabrica
                .ponte()
                .await
                .receber(EventoMotor::PareamentoConcluido {
                    jid: TELEFONE_PROPRIO.parse().expect("jid"),
                    lid: LID_PROPRIO.parse().expect("lid"),
                });
            esperar_estado(&cliente, |e| e.pareamento.is_none()).await;
            let saiu = desconectar(&cliente).await;
            let depois = esperar_estado(&cliente, |e| e.pareamento.is_some()).await;
            let de_novo = desconectar(&cliente).await;
            sinal.send(()).expect("o serve espera o sinal");
            (saiu, depois, de_novo)
        };
        let servido = servir(
            &opcoes,
            &fabrica,
            async move {
                let _ = parada.await;
            },
            || (),
        );
        let (servido, (saiu, depois, de_novo)) = tokio::join!(servido, celular);

        servido.expect("encerra sem erro no sinal");
        assert_eq!(saiu.expect("logout"), serde_json::json!({"ok": true}));
        assert!(
            fabrica.motor.chamadas().iter().any(|c| c.metodo == "sair"),
            "o logout não chegou ao motor"
        );
        assert!(
            !depois.pareamento.expect("conexão").desconectada,
            "o logout pedido pela API não é o celular que desconectou"
        );
        assert!(
            matches!(de_novo, Err(ErroSock::Servidor { status: 409, .. })),
            "{de_novo:?}"
        );
        let banco = a.raiz.path().join("historico.db");
        let chave = Chave::carregar_ou_criar(&opcoes.chave, &banco).expect("a chave ficou");
        zap_historico::Historico::abrir(&banco, &chave).expect("o histórico ficou e abre");
    }

    /// A pasta de uma conta com a sessão gravada (o banco e o WAL), a trava tomada e o motor falso
    /// aberto nela.
    async fn conta_aberta(fabrica: &FabricaFalsa) -> (tempfile::TempDir, Trava) {
        let pasta = tempfile::tempdir().expect("pasta");
        for arquivo in ["sessao.db", "sessao.db-wal"] {
            std::fs::write(pasta.path().join(arquivo), b"sessao").expect("sessão gravada");
        }
        let trava = travar_instancia(pasta.path()).expect("trava");
        fabrica
            .iniciar(
                pasta.path(),
                &Chave::de_bytes([0x5a; 32]),
                Arc::new(Ponte::nova()),
            )
            .await
            .expect("motor falso");
        (pasta, trava)
    }

    #[tokio::test]
    async fn desvinculado_no_celular_apaga_a_sessao_depois_de_desconectar() {
        let fabrica = FabricaFalsa::nova(MotorFalso::default());
        let (pasta, _trava) = conta_aberta(&fabrica).await;

        esquecer_sessao(&fabrica, pasta.path())
            .await
            .expect("a sessão sai");

        assert_eq!(
            fabrica.sessao_ao_desconectar(),
            Some(true),
            "a sessão sai depois do desconectar"
        );
        for arquivo in ["sessao.db", "sessao.db-wal"] {
            assert!(
                !pasta.path().join(arquivo).exists(),
                "{arquivo} ficou com a credencial revogada"
            );
        }
    }

    /// O fim do comando não espera além do prazo a tarefa bloqueante que sobrou (o envio de um
    /// agendamento preso no socket dos agentes).
    #[test]
    fn encerramento_nao_espera_a_tarefa_bloqueante_alem_do_prazo() {
        let (soltar, preso) = std::sync::mpsc::channel::<()>();
        let (avisar, terminou) = std::sync::mpsc::channel();
        let comando = std::thread::spawn(move || {
            let resultado = executar_com_prazo(Duration::ZERO, async move {
                tokio::task::spawn_blocking(move || {
                    let _ = preso.recv();
                });
                Ok(())
            });
            let _ = avisar.send(resultado.is_ok());
        });

        let terminado = terminou.recv_timeout(TETO);
        let _ = soltar.send(());
        comando.join().expect("a thread do comando termina");

        assert_eq!(terminado, Ok(true), "o comando esperou a tarefa bloqueante");
    }

    #[tokio::test]
    async fn serve_converte_o_banco_em_claro_antes_de_abrir_o_motor() {
        let a = Ambiente::novo();
        let banco = a.raiz.path().join("historico.db");
        let fixture = Path::new(env!("CARGO_MANIFEST_DIR"))
            .join("../zap-historico/tests/fixtures/historico-v12-claro.db");
        std::fs::copy(fixture, &banco).expect("fixture em claro");
        let fabrica = FabricaFalsa::sem_sessao();

        servir(
            &a.opcoes("pessoal"),
            &fabrica,
            std::future::ready(()),
            || (),
        )
        .await
        .expect("a parada encerra sem erro");

        let cabecalho = std::fs::read(&banco).expect("banco")[..16].to_vec();
        assert_ne!(cabecalho, b"SQLite format 3\0", "o banco ficou cifrado");
        assert!(
            a.raiz.path().join("historico.db.pre-rust").exists(),
            "o original fica guardado"
        );
    }

    #[tokio::test]
    async fn conta_de_pessoa_tem_a_agenda_e_nao_tem_a_ponte() {
        for conta in ["pessoal", "loja"] {
            let a = Ambiente::novo();
            conferir_rotas_da_conta(
                &a,
                conta,
                [
                    ("GET", "/api/agendamentos", StatusCode::OK),
                    ("GET", "/agente/configuracao", StatusCode::NOT_FOUND),
                ],
            )
            .await;
        }
    }

    #[tokio::test]
    async fn conta_marcada_como_agente_tem_a_ponte_e_nao_tem_a_agenda() {
        let a = Ambiente::novo();
        a.marcar_agente("loja");
        conferir_rotas_da_conta(
            &a,
            "loja",
            [
                ("GET", "/agente/configuracao", StatusCode::OK),
                // A conta de agente não roda a agenda: a rota que a usa fica indisponível.
                (
                    "POST",
                    "/api/agendamentos/1/apagar",
                    StatusCode::SERVICE_UNAVAILABLE,
                ),
            ],
        )
        .await;
    }

    async fn conferir_rotas_da_conta(
        a: &Ambiente,
        conta: &str,
        casos: [(&str, &str, StatusCode); 2],
    ) {
        let opcoes = a.opcoes(conta);
        let caminhos = caminhos_conta(&opcoes.raiz, conta).expect("caminhos");
        garantir_pasta(&caminhos.pasta).expect("pasta da conta");
        let chave = Chave::carregar_ou_criar(&opcoes.chave, &caminhos.historico).expect("chave");
        let motor: Arc<dyn Motor> = Arc::new(MotorFalso::default());
        let servico = Servico::abrir(
            motor,
            &caminhos.historico,
            &chave,
            Publicador::default(),
            Arc::new(RelogioSistema::default()),
        )
        .expect("serviço");
        let montada = Montada {
            servico,
            ponte: &Ponte::nova(),
            nova: false,
        };
        let mut tarefas = JoinSet::new();
        let montagem = montar(&opcoes, &caminhos, montada, &mut tarefas)
            .await
            .expect("montagem");
        let roteador = montagem.servidor.roteador();
        for (metodo, caminho, esperado) in casos {
            let pedido = Request::builder()
                .method(metodo)
                .uri(caminho)
                .body(Body::empty())
                .expect("pedido");
            let resposta = roteador.clone().oneshot(pedido).await.expect("resposta");
            assert_eq!(resposta.status(), esperado, "{conta}: {metodo} {caminho}");
        }
        tarefas.shutdown().await;
    }
}
