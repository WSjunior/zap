//! Testes das ações e dos envios, com o ambiente comum.

mod agentes;
mod anteriores;
mod chamadas;
mod conta;
mod conversa;
mod envio;
mod envio_midia;
mod grupos;
mod interacao;
mod mensagens;
mod perfil_agentes;

use std::sync::{Arc, Mutex};
use std::time::Duration;

use jiff::Timestamp;
use tempfile::TempDir;
use waproto::whatsapp as wa;

use zap_api::Evento;
use zap_historico::{Historico, Mensagem};
use zap_motor_contrato::async_trait;
use zap_servico::{
    Acoes, Assinatura, ErroPreparo, ExtensaoGravacao, Gravador, Midias, Preparada, PreparadorMidia,
    Publicador, Relogio, SemExtensao, Servico, Voz,
};

use crate::apoio::{MotorFalso, abrir_historico, abrir_leitura};

/// Relógio que o teste avança.
pub(crate) struct RelogioAjustavel(Mutex<Timestamp>);

impl RelogioAjustavel {
    pub(crate) fn em(segundos: i64) -> Self {
        Self(Mutex::new(
            Timestamp::from_second(segundos).expect("instante dos testes"),
        ))
    }

    pub(crate) fn definir(&self, segundos: i64) {
        *self.0.lock().expect("trava do relógio") =
            Timestamp::from_second(segundos).expect("instante dos testes");
    }
}

impl Relogio for RelogioAjustavel {
    fn agora(&self) -> Timestamp {
        *self.0.lock().expect("trava do relógio")
    }

    fn fuso(&self) -> jiff::tz::TimeZone {
        crate::apoio::sao_paulo()
    }
}

/// Preparo de mídia sem o ffmpeg: o vídeo sai com 320x240, 2 s e uma miniatura qualquer; a voz,
/// com um Ogg de 4 bytes, 3 s e a forma de onda em 50.
pub(crate) struct PreparadorFalso;

#[async_trait]
impl PreparadorMidia for PreparadorFalso {
    async fn video(&self, _dados: Vec<u8>) -> Preparada {
        Preparada {
            largura: 320,
            altura: 240,
            duracao: 2,
            miniatura: b"mini".to_vec(),
        }
    }

    async fn voz(&self, _dados: Vec<u8>) -> Result<Voz, ErroPreparo> {
        Ok(Voz {
            ogg: b"OggS".to_vec(),
            segundos: 3,
            onda: vec![50; 64],
        })
    }
}

/// As ações sobre o motor falso (aceitando os envios), um histórico cifrado temporário, o cache
/// de mídia na mesma pasta, o [`PreparadorFalso`], o relógio em 1000 e uma assinatura dos eventos.
pub(crate) struct AmbienteAcoes {
    pub(crate) motor: Arc<MotorFalso>,
    pub(crate) historico: Arc<Historico>,
    pub(crate) servico: Servico,
    pub(crate) gravador: Gravador,
    pub(crate) acoes: Acoes,
    pub(crate) relogio: Arc<RelogioAjustavel>,
    pub(crate) midias: Midias,
    eventos: Assinatura,
    _pasta: TempDir,
}

impl AmbienteAcoes {
    pub(crate) fn novo() -> Self {
        Self::com_extensao(|_| Arc::new(SemExtensao))
    }

    /// Ambiente com a extensão da gravação montada sobre o serviço.
    pub(crate) fn com_extensao(
        extensao: impl FnOnce(&Servico) -> Arc<dyn ExtensaoGravacao>,
    ) -> Self {
        Self::com_extensao_sobre(|servico| servico, extensao)
    }

    /// Como [`AmbienteAcoes::com_extensao`], com o serviço ajustado antes (a política de uma
    /// conta de agente, por exemplo).
    pub(crate) fn com_extensao_sobre(
        ajuste: impl FnOnce(Servico) -> Servico,
        extensao: impl FnOnce(&Servico) -> Arc<dyn ExtensaoGravacao>,
    ) -> Self {
        let pasta = tempfile::tempdir().expect("pasta temporária");
        let caminho = pasta.path().join("historico.db");
        let historico = Arc::new(abrir_historico(&caminho));
        let leitura = Arc::new(abrir_leitura(&caminho));
        let motor = Arc::new(MotorFalso::default());
        motor.ecoar_envios();
        let publicador = Publicador::default();
        let eventos = publicador.assinar(1000);
        let relogio = Arc::new(RelogioAjustavel::em(1000));
        let servico = ajuste(Servico::novo(
            motor.clone(),
            Arc::clone(&historico),
            leitura,
            publicador,
            relogio.clone(),
        ));
        let gravador = Gravador::novo(servico.clone(), extensao(&servico));
        let midias = Midias::nova(servico.clone(), pasta.path().join("midia"));
        let acoes = Acoes::novo(servico.clone(), gravador.clone())
            .com_midias(midias.clone())
            .com_preparador(Arc::new(PreparadorFalso));
        Self {
            motor,
            historico,
            servico,
            gravador,
            acoes,
            relogio,
            midias,
            eventos,
            _pasta: pasta,
        }
    }

    /// Grava a mensagem direto no histórico.
    pub(crate) fn salvar(&self, mensagem: Mensagem) {
        self.historico
            .salvar_mensagem(&mensagem)
            .expect("salvar mensagem");
    }

    /// A primeira linha da consulta, em texto.
    pub(crate) fn linha(&self, consulta: &str) -> Vec<String> {
        let resultado = self.historico.consultar(consulta, 1).expect(consulta);
        resultado.linhas.into_iter().next().unwrap_or_default()
    }

    /// As mensagens entregues ao `enviar` do motor, em ordem.
    pub(crate) fn enviadas(&self) -> Vec<wa::Message> {
        self.motor
            .enviados()
            .into_iter()
            .map(|p| p.mensagem)
            .collect()
    }

    /// Os detalhes das chamadas a um método do motor.
    pub(crate) fn chamadas(&self, metodo: &str) -> Vec<String> {
        self.motor
            .chamadas()
            .into_iter()
            .filter(|c| c.metodo == metodo)
            .map(|c| c.detalhe)
            .collect()
    }

    /// O próximo evento publicado com o nome pedido, esperando até 5 s (as gravações que seguem
    /// um envio rodam numa tarefa própria).
    pub(crate) async fn proximo(&mut self, nome: &str) -> Arc<Evento> {
        tokio::time::timeout(Duration::from_secs(5), async {
            loop {
                let evento = self.eventos.receber().await.expect("publicador vivo");
                if evento.nome() == nome {
                    return evento;
                }
            }
        })
        .await
        .unwrap_or_else(|_| panic!("evento {nome:?} não publicado"))
    }

    /// Os nomes dos eventos já publicados e ainda não lidos.
    pub(crate) fn publicados(&mut self) -> Vec<&'static str> {
        let mut nomes = Vec::new();
        while let Some(evento) = self.eventos.tentar_receber() {
            nomes.push(evento.nome());
        }
        nomes
    }
}

/// Mensagem de texto recebida, para preparar o histórico.
pub(crate) fn recebida(conversa: &str, id: &str, remetente: &str, em: i64) -> Mensagem {
    Mensagem {
        conversa: conversa.to_owned(),
        id: id.to_owned(),
        remetente: remetente.to_owned(),
        em,
        tipo: "texto".to_owned(),
        ..Mensagem::default()
    }
}
