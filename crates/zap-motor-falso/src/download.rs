//! O [`DownloadFalso`]: a resposta programada do `baixar_midia` do motor falso.

use zap_motor_contrato::ErroMotor;

/// Resposta programada do `baixar_midia` do [`MotorFalso`](crate::MotorFalso).
pub struct DownloadFalso {
    pub(crate) resultado: Result<u64, ErroMotor>,
    pub(crate) conteudo: Vec<u8>,
    pub(crate) portao: Option<tokio::sync::watch::Receiver<bool>>,
    pub(crate) gravar_antes: bool,
    pub(crate) panico: bool,
}

impl DownloadFalso {
    /// Download que dá certo e grava `conteudo` no destino.
    pub fn grava(conteudo: &[u8]) -> Self {
        Self {
            resultado: Ok(conteudo.len() as u64),
            conteudo: conteudo.to_vec(),
            portao: None,
            gravar_antes: false,
            panico: false,
        }
    }

    /// Download que falha com `erro`, sem gravar nada.
    pub fn falha(erro: ErroMotor) -> Self {
        Self {
            resultado: Err(erro),
            conteudo: Vec::new(),
            portao: None,
            gravar_antes: false,
            panico: false,
        }
    }

    /// Download que entra em pânico no motor, já registrado como chamada.
    pub fn panico() -> Self {
        Self {
            panico: true,
            ..Self::grava(b"")
        }
    }

    /// Segura o download, já registrado como chamada, até o portão abrir (`true`).
    pub fn segurado(mut self, portao: tokio::sync::watch::Receiver<bool>) -> Self {
        self.portao = Some(portao);
        self
    }

    /// Como [`DownloadFalso::segurado`], gravando o conteúdo no destino antes de esperar o
    /// portão: o temporário existe enquanto o download está segurado.
    pub fn gravado_e_segurado(mut self, portao: tokio::sync::watch::Receiver<bool>) -> Self {
        self.gravar_antes = true;
        self.segurado(portao)
    }
}
