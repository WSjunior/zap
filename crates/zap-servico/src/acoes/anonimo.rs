//! Modo anônimo e presença: ligado, nenhum recibo de leitura sai e a conta não fica "online" com
//! a janela em foco. Não mexe nas configurações de privacidade do WhatsApp.

use std::sync::atomic::Ordering;

use zap_api::{Evento, ModoAnonimo};
use zap_motor_contrato::Presenca;

use super::{Acoes, ErroAcao};

/// Meta do modo no histórico: reiniciar o serviço não pode desligá-lo sem aviso.
const META_MODO_ANONIMO: &str = "modo_anonimo";

impl Acoes {
    /// Lê do histórico o modo que estava valendo (ao subir o serviço).
    ///
    /// # Errors
    ///
    /// [`ErroAcao::Servico`] quando o histórico falha.
    pub async fn carregar_modo_anonimo(&self) -> Result<(), ErroAcao> {
        let valor = self
            .servico
            .banco()
            .ler(|h| h.meta(META_MODO_ANONIMO))
            .await?;
        self.estado.anonimo.store(valor == "1", Ordering::SeqCst);
        Ok(())
    }

    /// Se o modo anônimo está ligado.
    pub fn modo_anonimo(&self) -> bool {
        self.estado.anonimo.load(Ordering::SeqCst)
    }

    /// Liga ou desliga o modo anônimo, guarda no histórico, ajusta a presença na hora (ligando
    /// com a janela em foco, a conta sai do "online"; desligando, volta) e avisa a página e o
    /// tray.
    ///
    /// # Errors
    ///
    /// [`ErroAcao::Servico`] quando o histórico falha; a falha da presença só vai para o log.
    pub async fn definir_modo_anonimo(&self, ligado: bool) -> Result<(), ErroAcao> {
        let valor = if ligado { "1" } else { "0" };
        self.servico
            .banco()
            .usar(move |h| h.definir_meta(META_MODO_ANONIMO, valor))
            .await?;
        self.estado.anonimo.store(ligado, Ordering::SeqCst);
        if let Err(erro) = self.enviar_presenca(None).await {
            log::warn!("erro ao ajustar presença do modo anônimo: {erro}");
        }
        self.servico
            .publicar(Evento::Anonimo(ModoAnonimo { ligado }));
        Ok(())
    }

    /// Com a janela em foco a conta fica "online", como no WhatsApp Web (e o celular deixa de
    /// notificar enquanto isso); no modo anônimo fica sempre indisponível.
    ///
    /// # Errors
    ///
    /// [`ErroAcao::Motor`] quando a presença não sai; [`ErroAcao::Prazo`] quando o WhatsApp não
    /// responde no prazo de envio (a trava da presença é solta).
    pub async fn definir_presenca(&self, disponivel: bool) -> Result<(), ErroAcao> {
        self.enviar_presenca(Some(disponivel)).await
    }

    /// Manda a presença pedida pela janela, filtrada pelo modo anônimo. A trava cobre o envio
    /// para que o foco e a troca de modo não cheguem fora de ordem, e o prazo a solta.
    async fn enviar_presenca(&self, pedida: Option<bool>) -> Result<(), ErroAcao> {
        let mut quer_online = self.estado.quer_online.lock().await;
        if let Some(pedida) = pedida {
            *quer_online = pedida;
        }
        let presenca = if *quer_online && !self.modo_anonimo() {
            Presenca::Disponivel
        } else {
            Presenca::Indisponivel
        };
        self.prazo(self.motor().definir_presenca(presenca)).await
    }
}
