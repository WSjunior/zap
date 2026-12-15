//! Binário de teste da decisão integrada da ponte de agente (Tarefa 5.7): sobe a conta pessoal
//! (a do dono) e a de agente `agentes`, cada uma com o próprio [`MotorFalso`], o próprio histórico cifrado e o
//! próprio socket real, e as liga por uma borda de transporte falsa. Só o WhatsApp é falso: as
//! rotas, as ações, a gravação, a fila do agente e o banco são os do `zap-servico`.
//!
//! Quem roda é o `test_decisao_integrada.py` do plugin de agente, no repositório dele,
//! com o plugin de verdade:
//!
//! ```text
//! cargo build -p zap-servico --example decisao_integrada
//! target/debug/examples/decisao_integrada <pasta-vazia>
//! ```
//!
//! Na pasta dada ficam as contas como no `serve` (a pessoal na raiz, a dos agentes em
//! `contas/agentes`, marcada como de agente pelo `conta.toml`), cada uma com `chave`,
//! `historico.db`, `zap.lock` e `zap.sock`. Com os dois
//! sockets escutando, o binário escreve uma linha JSON na saída padrão,
//! `{"principal": "<socket>", "agente": "<socket>"}`, que é o sinal de pronto.
//!
//! A borda liga as duas contas: o envio aceito pelo motor de uma conta é gravado pelo gancho
//! de durabilidade da outra antes de o envio responder, com o remetente e o ID do envio. O
//! menu de aprovação dos agentes chega ao dono vindo do bot de interação, e a escolha nativa
//! do dono chega aos agentes vinda do dono.
//!
//! O binário sai sozinho quando a entrada padrão fecha (o teste terminou ou morreu) ou quando o
//! processo pai muda (o pai morreu e o processo foi adotado), e apaga os sockets ao sair. Sai com
//! 1 quando algo falhou no caminho, com o motivo na saída de erro: envio fora da borda, gravação
//! da borda, servidor que terminou com erro, em pânico ou sem encerrar no teto.

use std::error::Error;
use std::io::{Read as _, Write as _};
use std::path::{Path, PathBuf};
use std::process::ExitCode;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::Duration;

use jiff::Timestamp;
use tokio::sync::{oneshot, watch};
use tokio::task::JoinHandle;
use wacore_binary::Jid;

use zap_historico::{Chave, Historico};
use zap_motor_contrato::{
    GravadorDuravel as _, InfoMensagem, MensagemRecebida, OrigemMensagem, ResultadoEnvio,
};
use zap_motor_falso::{EsperaEntrega, MotorFalso};
use zap_regras::agente::Politica;
use zap_regras::contas;
use zap_servico::{
    Acoes, Agente, Api, AutomacaoConversas, Conta, Escuta, ExtensaoAcoes, ExtensaoAgente,
    ExtensaoGravacao, FontePolitica, Fotos, Gravador, Midias, Papel, Publicador, RelogioSistema,
    Servico, Servidor, travar_instancia,
};

/// De quanto em quanto tempo o binário confere se o processo pai mudou.
const INTERVALO_PAI: Duration = Duration::from_millis(200);

/// Teto da espera por cada servidor encerrar: acima do prazo de encerramento do próprio servidor
/// (5 s), para o resultado do `servir` aparecer.
const TETO_ENCERRAR: Duration = Duration::from_secs(8);

/// O dono fictício.
const DONO: &str = "5511900000001@s.whatsapp.net";

/// O bot fictício, o telefone da conta dos agentes.
const BOT_INTERACAO: &str = "5511900000002@s.whatsapp.net";

/// O grupo fictício autorizado.
const GRUPO: &str = "120363000000000001@g.us";

/// Uma conta no ar: o motor falso, o gravador (para a borda) e o servidor no socket.
struct ContaNoAr {
    motor: Arc<MotorFalso>,
    gravador: Gravador,
    socket: PathBuf,
    servidor: JoinHandle<std::io::Result<()>>,
}

#[tokio::main(flavor = "current_thread")]
async fn main() -> Result<ExitCode, Box<dyn Error>> {
    let raiz = std::env::args_os()
        .nth(1)
        .map(PathBuf::from)
        .ok_or("uso: decisao_integrada <pasta>")?;
    let (parar, parado) = watch::channel(false);
    let falhou = Arc::new(AtomicBool::new(false));

    let pessoal = subir(&raiz, Conta::principal(), DONO, &parado).await?;
    let agentes = subir(
        &raiz,
        Conta::nova("agentes", Papel::Agente),
        BOT_INTERACAO,
        &parado,
    )
    .await?;
    pessoal.motor.entregar_envios(borda(
        agentes.gravador.clone(),
        DONO,
        BOT_INTERACAO,
        Arc::clone(&falhou),
    ));
    agentes.motor.entregar_envios(borda(
        pessoal.gravador.clone(),
        BOT_INTERACAO,
        DONO,
        Arc::clone(&falhou),
    ));

    let pronto = serde_json::json!({
        "principal": pessoal.socket,
        "agente": agentes.socket,
    });
    let mut saida = std::io::stdout().lock();
    writeln!(saida, "{pronto}")?;
    saida.flush()?;
    drop(saida);

    esperar_fim().await;
    // Sem servidor vivo, o envio falha, e o fim do binário vem igual.
    let _ = parar.send(true);
    for conta in [pessoal, agentes] {
        let socket = conta.socket.display();
        let falha = match tokio::time::timeout(TETO_ENCERRAR, conta.servidor).await {
            Ok(Ok(Ok(()))) => None,
            Ok(Ok(Err(erro))) => Some(format!("o servidor de {socket} terminou com erro: {erro}")),
            Ok(Err(erro)) => Some(format!("a tarefa do servidor de {socket} falhou: {erro}")),
            Err(_) => Some(format!(
                "o servidor de {socket} não encerrou em {TETO_ENCERRAR:?}"
            )),
        };
        if let Some(falha) = falha {
            eprintln!("{falha}");
            falhou.store(true, Ordering::SeqCst);
        }
    }
    if falhou.load(Ordering::SeqCst) {
        Ok(ExitCode::FAILURE)
    } else {
        Ok(ExitCode::SUCCESS)
    }
}

/// Monta a conta `conta` na pasta dela sob `raiz`, com o motor falso que é `proprio`, e põe o
/// servidor para escutar no socket da conta até `parado` virar `true`.
async fn subir(
    raiz: &Path,
    conta: Conta,
    proprio: &str,
    parado: &watch::Receiver<bool>,
) -> Result<ContaNoAr, Box<dyn Error>> {
    let pasta = contas::pasta(raiz, conta.nome())?;
    std::fs::create_dir_all(&pasta)?;
    let trava = travar_instancia(&pasta)?;
    let banco = pasta.join("historico.db");
    let chave = Chave::carregar_ou_criar(&pasta.join("chave"), &banco)?;
    let escrita = Arc::new(Historico::abrir(&banco, &chave)?);
    let leitura = Arc::new(Historico::abrir_leitura(&banco, &chave)?);
    let agente = conta.papel() == Papel::Agente;
    if agente {
        // O dono e o grupo autorizados, como o `zap contas agente` grava.
        let politica = Politica::nova(DONO, &[], &[GRUPO.to_owned()])?;
        zap_sock::gravar_conta(raiz, conta.nome(), &politica)?;
    }

    let motor = Arc::new(MotorFalso::default());
    motor.ecoar_envios();
    motor.definir_proprio(proprio);
    motor.gerar_ids_em_sequencia(&format!("{}-", conta.nome()));
    let mut servico = Servico::novo(
        motor.clone(),
        escrita,
        leitura,
        Publicador::default(),
        Arc::new(RelogioSistema::default()),
    );
    if agente {
        servico = servico.com_agente(FontePolitica::da_conta(raiz, conta.nome())?);
    }
    let acoes_na_gravacao = Arc::new(ExtensaoAcoes::nova(servico.clone()));
    let extensao: Arc<dyn ExtensaoGravacao> = if agente {
        Arc::new(ExtensaoAgente::nova(servico.clone(), acoes_na_gravacao))
    } else {
        acoes_na_gravacao
    };
    let gravador = Gravador::novo(servico.clone(), extensao);
    let midias = Midias::nova(servico.clone(), pasta.join("midia"));
    let acoes = Acoes::novo(servico.clone(), gravador.clone()).com_midias(midias.clone());
    let fotos = Fotos::nova(servico.clone(), pasta.join("fotos"));
    let automacao = AutomacaoConversas::nova(servico.clone(), acoes.clone());
    let api = Api::nova(
        servico.clone(),
        acoes.clone(),
        automacao,
        midias.clone(),
        fotos,
        conta.clone(),
        raiz.to_path_buf(),
    );
    let servidor = if agente {
        let ponte = Agente::novo(servico, acoes, midias, raiz.to_path_buf(), conta.nome());
        Servidor::novo(api).com_agente(ponte)
    } else {
        Servidor::novo(api)
    };

    let socket = pasta.join("zap.sock");
    let escuta = Escuta::abrir(&socket, &trava).await?;
    let mut parado = parado.clone();
    let servidor = tokio::spawn(async move {
        // A trava da instância vale enquanto o servidor escuta.
        let _trava = trava;
        servidor
            .servir(escuta, async move {
                // Sem quem pare, o servidor também encerra.
                let _ = parado.wait_for(|p| *p).await;
            })
            .await
    });
    Ok(ContaNoAr {
        motor,
        gravador,
        socket,
        servidor,
    })
}

/// A borda de transporte de uma conta: o envio aceito para `para` é gravado pelo `gravador` da
/// outra conta como recebido de `de`, antes de o envio responder. Envio para outro destino não
/// sai da conta (as duas contas são tudo o que existe) e, como a gravação que falha, marca
/// `falhou`: o binário sai com 1.
fn borda(
    gravador: Gravador,
    de: &'static str,
    para: &'static str,
    falhou: Arc<AtomicBool>,
) -> impl Fn(ResultadoEnvio) -> EsperaEntrega + Send + Sync + 'static {
    move |enviado| {
        let gravador = gravador.clone();
        let falhou = Arc::clone(&falhou);
        Box::pin(async move {
            if enviado.para.to_non_ad().to_string() != para {
                eprintln!(
                    "borda: envio para {} fora da borda; não entregue",
                    enviado.para
                );
                falhou.store(true, Ordering::SeqCst);
                return;
            }
            let remetente: Jid = de.parse().expect("JID fixo da borda");
            let recebida = MensagemRecebida {
                mensagem: enviado.mensagem,
                info: InfoMensagem {
                    origem: OrigemMensagem {
                        chat: remetente.clone(),
                        remetente,
                        ..OrigemMensagem::default()
                    },
                    id: enviado.id,
                    em: Timestamp::now().as_second(),
                    ..InfoMensagem::default()
                },
                expiracao_efemera: None,
            };
            if let Err(erro) = gravador.gravar_lote(&[recebida]).await {
                eprintln!("borda: a gravação do envio de {de} falhou: {erro}");
                falhou.store(true, Ordering::SeqCst);
            }
        })
    }
}

/// Espera a entrada padrão fechar ou o processo pai mudar.
async fn esperar_fim() {
    let (fechou, entrada_fechada) = oneshot::channel::<()>();
    // Thread própria e solta: a leitura bloqueante não segura o fim do processo.
    std::thread::spawn(move || {
        let mut entrada = std::io::stdin().lock();
        let mut descarte = [0u8; 256];
        while matches!(entrada.read(&mut descarte), Ok(lidos) if lidos > 0) {}
        let _ = fechou.send(());
    });
    let pai = std::os::unix::process::parent_id();
    let pai_mudou = async {
        let mut intervalo = tokio::time::interval(INTERVALO_PAI);
        while std::os::unix::process::parent_id() == pai {
            intervalo.tick().await;
        }
    };
    tokio::select! {
        _ = entrada_fechada => {}
        () = pai_mudou => {}
    }
}
