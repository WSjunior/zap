//! `zap pair --phone <número>`: vincula a conta por código digitado no celular e espera a
//! sincronização do histórico.

use std::future::Future;
use std::io::Write;
use std::path::PathBuf;
use std::sync::Arc;
use std::time::Duration;

use clap::Parser;

use zap_historico::Chave;
use zap_motor_contrato::Motor;
use zap_servico::{Gravador, Publicador, RelogioSistema, SemExtensao, Servico, travar_instancia};

use crate::cli::{Contexto, ErroCli, ErroDeFlag, analisar, pasta_de};
use crate::motor::{FabricaMotor, WhatsApp};
use crate::pastas::{Caminhos, caminho_chave, caminhos_conta, garantir_pasta};
use crate::ponte::{Pareamento, Ponte};
use crate::servico::{executar_no_runtime, sinal_de_parada};

/// Prazo para o código ser digitado e confirmado no celular. O motor só espera 30 s pelo socket
/// do WhatsApp; este é o prazo do comando.
const PRAZO_PAREAMENTO: Duration = Duration::from_mins(3);

/// Silêncio, depois do último lote de histórico, que encerra a espera.
pub(crate) const SILENCIO_HISTORICO: Duration = Duration::from_secs(60);

/// Espera máxima pelo histórico.
pub(crate) const MAXIMO_HISTORICO: Duration = Duration::from_mins(15);

/// `zap pair`: vincula a conta pelo código de pareamento (só na primeira vez), com o serviço parado.
#[derive(Debug, Parser)]
struct ArgsPair {
    /// Pasta de dados.
    #[arg(long, allow_hyphen_values = true)]
    data: Option<PathBuf>,
    /// Conta a parear: pessoal, agentes ou outra do `zap contas`.
    #[arg(long, default_value = "pessoal", allow_hyphen_values = true)]
    conta: String,
    /// Número no formato internacional, só dígitos (ex.: 5562999999999).
    #[arg(long, default_value = "", allow_hyphen_values = true)]
    phone: String,
}

/// `zap pair [--conta pessoal|agentes] --phone <número>`.
///
/// # Errors
///
/// Os de [`parear`].
pub(crate) fn comando(argumentos: &[String], ctx: &mut Contexto<'_>) -> Result<(), ErroCli> {
    let args: ArgsPair = analisar("pair", argumentos, ErroDeFlag::Sair, ctx)?;
    if args.phone.is_empty() {
        return Err(ErroCli::Mensagem("informe --phone".to_owned()));
    }
    let chave = caminho_chave(args.data.as_deref(), ctx.ambiente);
    let raiz = pasta_de(args.data, ctx);
    executar_no_runtime(async {
        let parada = sinal_de_parada()?;
        let pedido = Pedido {
            raiz: &raiz,
            conta: &args.conta,
            telefone: &args.phone,
            chave: &chave,
        };
        parear(&pedido, &WhatsApp::default(), ctx.saida, parada).await
    })
}

/// O que o `pair` precisa, já resolvido das flags e do ambiente.
pub(crate) struct Pedido<'a> {
    pub(crate) raiz: &'a std::path::Path,
    pub(crate) conta: &'a str,
    pub(crate) telefone: &'a str,
    pub(crate) chave: &'a std::path::Path,
}

/// Pareia a conta e espera o histórico. `parada` (SIGINT ou SIGTERM) encerra a espera como o
/// prazo, em qualquer etapa: antes da confirmação (na abertura do motor, no pedido do código ou
/// à espera do celular), o pareamento expira; depois, a espera do histórico acaba.
///
/// # Errors
///
/// Conta desconhecida, outra instância na pasta, chave ou histórico ilegível, sessão que já
/// existe, falha ao gerar o código, pareamento recusado ou não confirmado em 3 min.
pub(crate) async fn parear(
    pedido: &Pedido<'_>,
    fabrica: &dyn FabricaMotor,
    saida: &mut dyn Write,
    parada: impl Future<Output = ()>,
) -> Result<(), ErroCli> {
    let caminhos = caminhos_conta(pedido.raiz, pedido.conta)?;
    garantir_pasta(&caminhos.pasta)?;
    let _trava = travar_instancia(&caminhos.pasta)?;
    let chave = Chave::carregar_ou_criar(pedido.chave, &caminhos.historico)?;
    let ponte = Arc::new(Ponte::nova());
    let mut parada = std::pin::pin!(parada);
    let aberto = tokio::select! {
        aberto = fabrica.iniciar(&caminhos.pasta, &chave, ponte.clone()) => Some(aberto),
        () = &mut parada => None,
    };
    let resultado = match aberto {
        Some(Ok(motor)) => {
            sincronizar(pedido, &caminhos, &chave, motor, &ponte, saida, parada).await
        }
        Some(Err(erro)) => Err(erro),
        None => Err(expirado()),
    };
    fabrica.desconectar().await;
    resultado
}

/// O pareamento que não chegou à confirmação, pelo prazo ou pela parada.
fn expirado() -> ErroCli {
    ErroCli::Mensagem("pareamento expirou sem confirmação".to_owned())
}

/// O pareamento e a espera do histórico sobre o motor aberto.
async fn sincronizar(
    pedido: &Pedido<'_>,
    caminhos: &Caminhos,
    chave: &Chave,
    motor: Arc<dyn Motor>,
    ponte: &Ponte,
    saida: &mut dyn Write,
    parada: impl Future<Output = ()>,
) -> Result<(), ErroCli> {
    let servico = Servico::abrir(
        motor.clone(),
        &caminhos.historico,
        chave,
        Publicador::default(),
        Arc::new(RelogioSistema::default()),
    )?;
    let gravador = Gravador::novo(servico, Arc::new(SemExtensao));
    ponte.ligar(gravador.clone());
    let fila = tokio::spawn({
        let gravador = gravador.clone();
        async move { gravador.rodar().await }
    });
    let mut parada = std::pin::pin!(parada);
    let confirmacao = tokio::time::timeout(PRAZO_PAREAMENTO, async {
        let codigo = tokio::select! {
            codigo = motor.parear_por_codigo(pedido.telefone) => codigo.map_err(|erro| {
                ErroCli::Mensagem(format!("gerando código de pareamento: {erro}"))
            })?,
            () = &mut parada => return Ok(None),
        };
        write!(
            saida,
            "Código de pareamento: {codigo}\nNo celular: Aparelhos conectados > Conectar um aparelho > Conectar com número de telefone.\n"
        )?;
        tokio::select! {
            resultado = ponte.pareamento() => Ok(Some(resultado)),
            () = &mut parada => Ok(None),
        }
    })
    .await;
    let resultado = match confirmacao {
        Ok(Ok(Some(Pareamento::Concluido))) => {
            writeln!(
                saida,
                "Pareado. Aguardando a sincronização do histórico (pode levar alguns minutos)..."
            )?;
            let lotes = tokio::select! {
                lotes = gravador.aguardar_historico(SILENCIO_HISTORICO, MAXIMO_HISTORICO) => lotes,
                () = &mut parada => gravador.aguardar_historico(Duration::ZERO, Duration::ZERO).await,
            };
            // Grava os números dos `@lid` que a conexão completou.
            gravador.concluir_pendentes().await;
            writeln!(
                saida,
                "Sincronização concluída: {lotes} lotes gravados. Agora rode zap serve --conta {} (ou ative o serviço).",
                pedido.conta
            )?;
            Ok(())
        }
        Ok(Ok(Some(Pareamento::Falhou(motivo)))) => {
            Err(ErroCli::Mensagem(format!("pareamento falhou: {motivo}")))
        }
        Ok(Err(erro)) => Err(erro),
        Ok(Ok(None)) | Err(_) => Err(expirado()),
    };
    fila.abort();
    resultado
}

#[cfg(test)]
mod tests {
    use waproto::whatsapp as wa;

    use zap_motor_contrato::{ErroMotor, EventoMotor, LoteHistorico, ReceptorEventos as _};

    use super::*;
    use zap_motor_falso::{LID_PROPRIO, MotorFalso, TELEFONE_PROPRIO};

    use crate::testes::{FabricaFalsa, SocketFalso, rodar};

    const CODIGO: &str = "Código de pareamento: ABCD-1234\nNo celular: Aparelhos conectados > Conectar um aparelho > Conectar com número de telefone.\n";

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

        fn chave(&self) -> std::path::PathBuf {
            self.config.path().join("zap").join("chave")
        }

        /// Pareia com a fábrica e, ao mesmo tempo, roda `celular` com a ponte que o comando
        /// montou; devolve o resultado e o que saiu na saída padrão.
        async fn parear<F: Future<Output = ()>>(
            &self,
            fabrica: &FabricaFalsa,
            celular: impl FnOnce(Arc<Ponte>) -> F,
        ) -> (Result<(), ErroCli>, String) {
            let chave = self.chave();
            let pedido = Pedido {
                raiz: self.raiz.path(),
                conta: "pessoal",
                telefone: "5562999999999",
                chave: &chave,
            };
            let mut saida = Vec::new();
            let (resultado, ()) = tokio::join!(
                parear(&pedido, fabrica, &mut saida, std::future::pending()),
                async { celular(fabrica.ponte().await).await }
            );
            (resultado, String::from_utf8(saida).expect("saída em UTF-8"))
        }

        /// Pareia com a fábrica e manda a parada (SIGINT ou SIGTERM) assim que o comando entrega a
        /// ponte ao motor; devolve o resultado e o tempo que o comando levou.
        async fn interromper(&self, fabrica: &FabricaFalsa) -> (Result<(), ErroCli>, Duration) {
            let chave = self.chave();
            let pedido = Pedido {
                raiz: self.raiz.path(),
                conta: "pessoal",
                telefone: "5562999999999",
                chave: &chave,
            };
            let mut saida = Vec::new();
            let (sinal, parada) = tokio::sync::oneshot::channel::<()>();
            let inicio = tokio::time::Instant::now();
            let comando = async {
                tokio::join!(
                    parear(&pedido, fabrica, &mut saida, async move {
                        let _ = parada.await;
                    }),
                    async {
                        fabrica.ponte().await;
                        sinal.send(()).expect("o comando espera a parada");
                    }
                )
                .0
            };
            let resultado = tokio::time::timeout(Duration::from_hours(1), comando)
                .await
                .expect("o comando não atendeu a parada");
            (resultado, inicio.elapsed())
        }
    }

    fn lote_vazio() -> EventoMotor {
        EventoMotor::Historico(Box::new(LoteHistorico {
            tipo: wa::history_sync::HistorySyncType::Recent,
            id_pedido: None,
            conversas: Vec::new(),
            nomes: Vec::new(),
            pares_lid: Vec::new(),
        }))
    }

    #[test]
    fn exige_o_telefone() {
        let r = rodar(
            &["pair", "--data", "/tmp"],
            "",
            &[],
            &SocketFalso::default(),
        );
        assert_eq!((r.codigo, r.erro.as_str()), (1, "erro: informe --phone\n"));
    }

    #[tokio::test(start_paused = true)]
    async fn sem_confirmacao_expira_em_3_minutos() {
        let a = Ambiente::novo();
        let fabrica = FabricaFalsa::pareando(Ok("ABCD-1234".to_owned()));
        let inicio = tokio::time::Instant::now();
        let (resultado, saida) = a.parear(&fabrica, |_| async {}).await;
        assert_eq!(
            resultado.map_err(|e| e.to_string()),
            Err("pareamento expirou sem confirmação".to_owned())
        );
        assert_eq!(saida, CODIGO);
        assert!(
            inicio.elapsed() >= Duration::from_secs(180),
            "{:?}",
            inicio.elapsed()
        );
        assert!(fabrica.desconectado());
    }

    #[tokio::test(start_paused = true)]
    async fn parada_durante_a_abertura_do_motor_encerra_na_hora() {
        let a = Ambiente::novo();
        let fabrica = FabricaFalsa::nova(MotorFalso::default()).segurando_a_abertura();

        let (resultado, levou) = a.interromper(&fabrica).await;

        assert_eq!(
            resultado.map_err(|e| e.to_string()),
            Err("pareamento expirou sem confirmação".to_owned())
        );
        assert_eq!(levou, Duration::ZERO);
    }

    #[tokio::test(start_paused = true)]
    async fn parada_durante_o_pedido_do_codigo_encerra_na_hora() {
        let a = Ambiente::novo();
        let motor = MotorFalso::default();
        motor.travar("parear_por_codigo");
        let fabrica = FabricaFalsa::nova(motor);

        let (resultado, levou) = a.interromper(&fabrica).await;

        assert_eq!(
            resultado.map_err(|e| e.to_string()),
            Err("pareamento expirou sem confirmação".to_owned())
        );
        assert_eq!(levou, Duration::ZERO);
        assert!(fabrica.desconectado());
    }

    #[tokio::test(start_paused = true)]
    async fn confirmado_espera_os_lotes_do_historico() {
        let a = Ambiente::novo();
        let fabrica = FabricaFalsa::pareando(Ok("ABCD-1234".to_owned()));
        let (resultado, saida) = a
            .parear(&fabrica, |ponte| async move {
                ponte.receber(EventoMotor::PareamentoConcluido {
                    jid: TELEFONE_PROPRIO.parse().expect("JID"),
                    lid: LID_PROPRIO.parse().expect("LID"),
                });
                ponte.receber(lote_vazio());
                ponte.receber(lote_vazio());
            })
            .await;
        resultado.expect("pareado");
        assert_eq!(
            saida,
            format!(
                "{CODIGO}Pareado. Aguardando a sincronização do histórico (pode levar alguns minutos)...\n\
                 Sincronização concluída: 2 lotes gravados. Agora rode zap serve --conta pessoal (ou ative o serviço).\n"
            )
        );
        assert!(fabrica.desconectado());
        assert!(
            a.raiz.path().join("historico.db").exists(),
            "o histórico foi criado"
        );
    }

    #[tokio::test(start_paused = true)]
    async fn recusado_no_celular_falha_com_o_motivo() {
        let a = Ambiente::novo();
        let fabrica = FabricaFalsa::pareando(Ok("ABCD-1234".to_owned()));
        let (resultado, _) = a
            .parear(&fabrica, |ponte| async move {
                ponte.receber(EventoMotor::PareamentoFalhou {
                    motivo: "401".to_owned(),
                });
            })
            .await;
        assert_eq!(
            resultado.map_err(|e| e.to_string()),
            Err("pareamento falhou: 401".to_owned())
        );
    }

    #[tokio::test(start_paused = true)]
    async fn falha_ao_gerar_o_codigo() {
        let a = Ambiente::novo();
        let fabrica = FabricaFalsa::pareando(Err(ErroMotor::Desconectado));
        let (resultado, saida) = a.parear(&fabrica, |_| async {}).await;
        assert_eq!(
            resultado.map_err(|e| e.to_string()),
            Err("gerando código de pareamento: sem conexão com o WhatsApp".to_owned())
        );
        assert_eq!(saida, "");
        assert!(fabrica.desconectado());
    }
}
