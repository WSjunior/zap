//! A costura do motor no `serve` e no `pair`: a [`FabricaMotor`] abre o motor da conta sobre a
//! [`Ponte`] e o desconecta no fim; a de verdade é a [`WhatsApp`] (o `zap-motor`), e os testes
//! usam o motor falso.

use std::path::Path;
use std::sync::{Arc, Mutex, PoisonError};

use zap_historico::Chave;
use zap_motor::MotorWhatsApp;
use zap_motor_contrato::{Motor, async_trait};

use crate::cli::ErroCli;
use crate::ponte::Ponte;

/// Abre e desconecta o motor de uma conta.
#[async_trait]
pub(crate) trait FabricaMotor: Send + Sync {
    /// Abre a sessão em `pasta` com a `chave` do histórico e conecta, com a `ponte` no lugar do
    /// gravador e do receptor de eventos.
    ///
    /// # Errors
    ///
    /// A sessão que não abre (chave errada, arquivo corrompido, SQLite sem SQLCipher).
    async fn iniciar(
        &self,
        pasta: &Path,
        chave: &Chave,
        ponte: Arc<Ponte>,
    ) -> Result<Arc<dyn Motor>, ErroCli>;

    /// Como [`FabricaMotor::iniciar`], mas só conecta uma sessão já pareada: é a abertura do
    /// `serve`, que não pareia.
    ///
    /// # Errors
    ///
    /// [`zap_motor::ErroInicio::SemSessao`] (em [`ErroCli::Inicio`]) sem sessão pareada, sem ter
    /// conectado, e os de [`FabricaMotor::iniciar`].
    async fn iniciar_pareado(
        &self,
        pasta: &Path,
        chave: &Chave,
        ponte: Arc<Ponte>,
    ) -> Result<Arc<dyn Motor>, ErroCli>;

    /// Desconecta do WhatsApp o motor aberto e grava o estado pendente da sessão. Pode repetir.
    async fn desconectar(&self);
}

/// O motor de verdade, pela whatsapp-rust.
#[derive(Default)]
pub(crate) struct WhatsApp {
    aberto: Mutex<Option<Arc<MotorWhatsApp>>>,
}

impl WhatsApp {
    /// Guarda o motor aberto para o [`FabricaMotor::desconectar`].
    fn guardar(&self, motor: MotorWhatsApp) -> Arc<dyn Motor> {
        let motor = Arc::new(motor);
        *self.aberto.lock().unwrap_or_else(PoisonError::into_inner) = Some(motor.clone());
        motor
    }
}

#[async_trait]
impl FabricaMotor for WhatsApp {
    async fn iniciar(
        &self,
        pasta: &Path,
        chave: &Chave,
        ponte: Arc<Ponte>,
    ) -> Result<Arc<dyn Motor>, ErroCli> {
        let motor = MotorWhatsApp::iniciar(pasta, chave.bytes(), ponte.clone(), ponte).await?;
        Ok(self.guardar(motor))
    }

    async fn iniciar_pareado(
        &self,
        pasta: &Path,
        chave: &Chave,
        ponte: Arc<Ponte>,
    ) -> Result<Arc<dyn Motor>, ErroCli> {
        let motor =
            MotorWhatsApp::iniciar_pareado(pasta, chave.bytes(), ponte.clone(), ponte).await?;
        Ok(self.guardar(motor))
    }

    async fn desconectar(&self) {
        let aberto = self
            .aberto
            .lock()
            .unwrap_or_else(PoisonError::into_inner)
            .clone();
        if let Some(motor) = aberto {
            motor.desconectar().await;
        }
    }
}
