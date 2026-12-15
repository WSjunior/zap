//! A conta sem sessão no `zap serve`: abre o motor quando a interface pede um QR code ou um
//! código, acompanha o celular e devolve o motor já conectado ao serviço.
//!
//! O motor fica fechado enquanto ninguém pede nada e depois que os QR codes vencem: um serviço
//! esquecido sem conta não fica batendo no WhatsApp.

use std::path::Path;
use std::sync::Arc;

use tokio::sync::mpsc;

use zap_api::CodigoPareamento;
use zap_historico::Chave;
use zap_motor_contrato::{ErroMotor, EventoMotor, Motor};
use zap_servico::{Conexao, PedidoConexao, Relogio};

use crate::cli::ErroCli;
use crate::motor::FabricaMotor;
use crate::ponte::Ponte;

/// Quanto vale o código, em segundos (a validade que a whatsapp-rust informa).
const VALIDADE_CODIGO: i64 = 180;

/// A conta que o celular acabou de aceitar. É o mesmo motor do pareamento: as mensagens que ele
/// recebe esperam na ponte até o gravador ligar.
pub(crate) struct Conectada {
    pub(crate) motor: Arc<dyn Motor>,
    pub(crate) ponte: Arc<Ponte>,
}

/// Onde e com que o motor da conta abre.
pub(crate) struct Abertura<'a> {
    pub(crate) fabrica: &'a dyn FabricaMotor,
    pub(crate) pasta: &'a Path,
    pub(crate) chave: &'a Chave,
}

/// O motor aberto para parear, com os avisos dele.
struct Aberto {
    conta: Conectada,
    avisos: mpsc::UnboundedReceiver<EventoMotor>,
}

enum Passo {
    Pedido(PedidoConexao),
    Aviso(EventoMotor),
}

/// Atende os pedidos da interface até o celular aceitar a conta.
pub(crate) async fn conectar(
    abertura: &Abertura<'_>,
    conexao: &Conexao,
    mut pedidos: mpsc::Receiver<PedidoConexao>,
    relogio: &dyn Relogio,
) -> Conectada {
    let mut aberto: Option<Aberto> = None;
    loop {
        match proximo(&mut aberto, &mut pedidos).await {
            Passo::Pedido(PedidoConexao::Qr) => {
                if aberto.is_none() || conexao.estado().qr_vencido {
                    aberto = abertura.reabrir(conexao).await.ok();
                }
            }
            Passo::Pedido(PedidoConexao::Codigo { telefone, resposta }) => {
                let gerado = gerar(abertura, conexao, &mut aberto, telefone, relogio).await;
                if let Ok(codigo) = &gerado {
                    conexao.mudar(|e| {
                        e.codigo = Some(codigo.clone());
                        e.erro.clear();
                    });
                }
                // Quem pediu pode ter fechado a janela; o código continua no estado.
                let _ = resposta.send(gerado);
            }
            Passo::Aviso(EventoMotor::PareamentoConcluido { .. }) => {
                if let Some(aberto) = aberto.take() {
                    conexao.mudar(|e| {
                        e.confirmado = true;
                        e.erro.clear();
                    });
                    return aberto.conta;
                }
            }
            Passo::Aviso(aviso) => {
                if acompanhar(conexao, aviso, relogio) {
                    aberto = None;
                    abertura.fabrica.desconectar().await;
                }
            }
        }
    }
}

/// O próximo pedido da interface ou aviso do motor, o que vier antes.
async fn proximo(
    aberto: &mut Option<Aberto>,
    pedidos: &mut mpsc::Receiver<PedidoConexao>,
) -> Passo {
    let aviso = async {
        match aberto {
            Some(aberto) => match aberto.avisos.recv().await {
                Some(aviso) => aviso,
                // A ponte guarda o emissor e vive junto com o motor aberto.
                None => std::future::pending().await,
            },
            None => std::future::pending().await,
        }
    };
    tokio::select! {
        Some(pedido) = pedidos.recv() => Passo::Pedido(pedido),
        aviso = aviso => Passo::Aviso(aviso),
    }
}

/// Aplica o aviso ao estado; diz se o motor deve fechar.
fn acompanhar(conexao: &Conexao, aviso: EventoMotor, relogio: &dyn Relogio) -> bool {
    match aviso {
        EventoMotor::QrPareamento { codigo } => {
            conexao.mudar(|e| {
                e.qr = codigo;
                e.qr_vencido = false;
            });
            false
        }
        EventoMotor::QrPareamentoEsgotado => {
            let agora = relogio.agora().as_second();
            let mut codigo_valendo = false;
            conexao.mudar(|e| {
                e.qr.clear();
                e.qr_vencido = true;
                codigo_valendo = e.codigo.as_ref().is_some_and(|c| c.valido_ate > agora);
            });
            // Fechar agora mataria o código que ainda pode ser digitado no celular.
            !codigo_valendo
        }
        EventoMotor::CodigoPareamentoVencido => {
            conexao.mudar(|e| {
                e.codigo = None;
                e.erro = "O celular não concluiu a conexão. Gere outro código.".to_owned();
            });
            false
        }
        EventoMotor::PareamentoFalhou { motivo } => {
            log::warn!("o pareamento falhou: {motivo}");
            conexao.mudar(|e| {
                e.qr.clear();
                e.qr_vencido = true;
                e.codigo = None;
                e.erro = "O WhatsApp recusou a conexão. Tente de novo.".to_owned();
            });
            true
        }
        _ => false,
    }
}

/// Pede o código ao WhatsApp, abrindo o motor se preciso.
async fn gerar(
    abertura: &Abertura<'_>,
    conexao: &Conexao,
    aberto: &mut Option<Aberto>,
    telefone: String,
    relogio: &dyn Relogio,
) -> Result<CodigoPareamento, ErroMotor> {
    let aberto = match aberto {
        // Com os QR codes vencidos, o WhatsApp pode já ter encerrado esta abertura.
        Some(aberto) if !conexao.estado().qr_vencido => aberto,
        _ => aberto.insert(
            abertura
                .reabrir(conexao)
                .await
                .map_err(|erro| ErroMotor::Motor(erro.to_string()))?,
        ),
    };
    let codigo = aberto.conta.motor.parear_por_codigo(&telefone).await?;
    Ok(CodigoPareamento {
        codigo,
        telefone,
        valido_ate: relogio.agora().as_second() + VALIDADE_CODIGO,
    })
}

impl Abertura<'_> {
    /// Fecha o motor que houver e abre outro, com o estado limpo para a rodada nova.
    async fn reabrir(&self, conexao: &Conexao) -> Result<Aberto, ErroCli> {
        self.fabrica.desconectar().await;
        conexao.mudar(|e| {
            e.qr.clear();
            e.qr_vencido = false;
            e.codigo = None;
            e.erro.clear();
        });
        let (ponte, avisos) = Ponte::com_avisos();
        let ponte = Arc::new(ponte);
        match self
            .fabrica
            .iniciar(self.pasta, self.chave, ponte.clone())
            .await
        {
            Ok(motor) => Ok(Aberto {
                conta: Conectada { motor, ponte },
                avisos,
            }),
            Err(erro) => {
                log::error!("o motor não abriu para conectar a conta: {erro}");
                conexao.mudar(|e| {
                    e.qr_vencido = true;
                    e.erro = format!("Não foi possível começar a conexão: {erro}");
                });
                Err(erro)
            }
        }
    }
}

#[cfg(test)]
mod tests {
    use std::time::Duration;

    use jiff::Timestamp;
    use tokio::sync::oneshot;

    use zap_api::EstadoPareamento;
    use zap_motor_contrato::ReceptorEventos as _;
    use zap_motor_falso::{LID_PROPRIO, TELEFONE_PROPRIO};

    use super::*;
    use crate::testes::FabricaFalsa;

    /// Teto das esperas: só estoura se o código travar.
    const TETO: Duration = Duration::from_secs(30);

    struct RelogioParado;

    impl Relogio for RelogioParado {
        fn agora(&self) -> Timestamp {
            Timestamp::from_second(1_000).expect("instante")
        }

        fn fuso(&self) -> jiff::tz::TimeZone {
            jiff::tz::TimeZone::UTC
        }
    }

    /// O que o teste usa no lugar da interface e do celular.
    struct Lado {
        conexao: Conexao,
        pedidos: mpsc::Sender<PedidoConexao>,
    }

    impl Lado {
        async fn pedir_qr(&self) {
            self.pedidos
                .send(PedidoConexao::Qr)
                .await
                .expect("a conexão atende");
        }

        async fn pedir_codigo(&self) -> Result<CodigoPareamento, ErroMotor> {
            let (resposta, gerado) = oneshot::channel();
            self.pedidos
                .send(PedidoConexao::Codigo {
                    telefone: "5511900000000".to_owned(),
                    resposta,
                })
                .await
                .expect("a conexão atende");
            gerado.await.expect("resposta")
        }

        /// Espera o estado satisfazer `condicao`.
        async fn estado(&self, condicao: impl Fn(&EstadoPareamento) -> bool) -> EstadoPareamento {
            loop {
                let estado = self.conexao.estado();
                if condicao(&estado) {
                    return estado;
                }
                tokio::task::yield_now().await;
            }
        }
    }

    /// Roda a conexão com `roteiro` no lugar da interface e do celular, até o celular aceitar.
    async fn rodar<T>(
        fabrica: &FabricaFalsa,
        roteiro: impl AsyncFnOnce(&Lado) -> T,
    ) -> (Conectada, T) {
        let chave = Chave::de_bytes([0x5a; 32]);
        let abertura = Abertura {
            fabrica,
            pasta: Path::new("/pasta"),
            chave: &chave,
        };
        let (conexao, _) = Conexao::nova(false);
        let (pedidos, receptor) = mpsc::channel(4);
        let lado = Lado { conexao, pedidos };
        let juntos = async {
            tokio::join!(
                conectar(&abertura, &lado.conexao, receptor, &RelogioParado),
                roteiro(&lado)
            )
        };
        tokio::time::timeout(TETO, juntos).await.expect("no teto")
    }

    fn qr(codigo: &str) -> EventoMotor {
        EventoMotor::QrPareamento {
            codigo: codigo.to_owned(),
        }
    }

    fn aceito() -> EventoMotor {
        EventoMotor::PareamentoConcluido {
            jid: TELEFONE_PROPRIO.parse().expect("jid"),
            lid: LID_PROPRIO.parse().expect("lid"),
        }
    }

    #[tokio::test]
    async fn qr_pedido_acompanha_o_motor_ate_o_celular_aceitar() {
        let fabrica = FabricaFalsa::sem_sessao();
        let (_, estado) = rodar(&fabrica, async |lado| {
            assert_eq!(fabrica.aberturas(), 0, "sem pedido, o motor não abre");
            lado.pedir_qr().await;
            let ponte = fabrica.ponte().await;
            ponte.receber(qr("2@um"));
            lado.estado(|e| e.qr == "2@um").await;
            ponte.receber(qr("2@dois"));
            lado.estado(|e| e.qr == "2@dois").await;
            // A segunda janela que pede o QR code usa o que já está na tela.
            lado.pedir_qr().await;
            ponte.receber(aceito());
            lado.estado(|e| e.confirmado).await
        })
        .await;
        assert_eq!(estado.qr, "2@dois");
        assert_eq!(fabrica.aberturas(), 1);
    }

    #[tokio::test]
    async fn qr_vencido_fecha_o_motor_e_o_pedido_novo_abre_outro() {
        let fabrica = FabricaFalsa::sem_sessao();
        rodar(&fabrica, async |lado| {
            lado.pedir_qr().await;
            let ponte = fabrica.ponte().await;
            ponte.receber(qr("2@um"));
            ponte.receber(EventoMotor::QrPareamentoEsgotado);
            let vencido = lado.estado(|e| e.qr_vencido).await;
            assert_eq!(vencido.qr, "", "o QR code velho sai da tela");
            while !fabrica.desconectado() {
                tokio::task::yield_now().await;
            }
            lado.pedir_qr().await;
            lado.estado(|e| !e.qr_vencido).await;
            while fabrica.aberturas() < 2 {
                tokio::task::yield_now().await;
            }
            fabrica.ponte().await.receber(aceito());
        })
        .await;
        assert_eq!(fabrica.aberturas(), 2);
    }

    #[tokio::test]
    async fn codigo_continua_valendo_depois_que_os_qr_codes_vencem() {
        let fabrica = FabricaFalsa::pareando(Ok("ABCD-1234".to_owned()));
        rodar(&fabrica, async |lado| {
            let codigo = lado.pedir_codigo().await.expect("código");
            assert_eq!(
                codigo,
                CodigoPareamento {
                    codigo: "ABCD-1234".to_owned(),
                    telefone: "5511900000000".to_owned(),
                    valido_ate: 1_180,
                }
            );
            let ponte = fabrica.ponte().await;
            ponte.receber(EventoMotor::QrPareamentoEsgotado);
            let estado = lado.estado(|e| e.qr_vencido).await;
            assert_eq!(estado.codigo, Some(codigo));
            assert!(!fabrica.desconectado());
            ponte.receber(aceito());
        })
        .await;
        assert_eq!(fabrica.aberturas(), 1, "o motor do código continua aberto");
    }

    #[tokio::test]
    async fn codigo_recusado_volta_a_quem_pediu_e_a_conexao_continua() {
        let fabrica = FabricaFalsa::pareando(Err(ErroMotor::Desconectado));
        rodar(&fabrica, async |lado| {
            assert_eq!(lado.pedir_codigo().await, Err(ErroMotor::Desconectado));
            assert_eq!(lado.conexao.estado().codigo, None);
            fabrica.ponte().await.receber(aceito());
        })
        .await;
    }

    #[tokio::test]
    async fn recusa_do_whatsapp_aparece_e_pede_outro_qr_code() {
        let fabrica = FabricaFalsa::sem_sessao();
        rodar(&fabrica, async |lado| {
            lado.pedir_qr().await;
            let ponte = fabrica.ponte().await;
            ponte.receber(qr("2@um"));
            ponte.receber(EventoMotor::PareamentoFalhou {
                motivo: "chave inválida".to_owned(),
            });
            let estado = lado.estado(|e| !e.erro.is_empty()).await;
            assert!(estado.qr_vencido);
            lado.pedir_qr().await;
            while fabrica.aberturas() < 2 {
                tokio::task::yield_now().await;
            }
            assert_eq!(lado.conexao.estado().erro, "");
            fabrica.ponte().await.receber(aceito());
        })
        .await;
    }
}
