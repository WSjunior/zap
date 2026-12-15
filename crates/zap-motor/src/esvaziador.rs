//! A fila ordenada que leva os eventos do motor ao [`ReceptorEventos`].
//!
//! O barramento da whatsapp-rust chama o handler na própria tarefa de despacho
//! (`wacore/src/types/events.rs:407-414`); o `ChannelEventHandler` só enfileira. Uma tarefa só,
//! o [`Esvaziador`], tira os eventos da fila em ordem, converte e entrega.
//!
//! A whatsapp-rust não emite evento de lista de bloqueio: a cada `Connected`, o esvaziador
//! dispara a consulta da lista de bloqueio numa tarefa e entrega
//! [`EventoMotor::ListaDeBloqueio`] por esta mesma fila quando ela volta, depois do
//! [`EventoMotor::Conectado`].

use std::future::Future;
use std::pin::Pin;
use std::sync::Arc;

use tokio::sync::mpsc;
use tokio::task::JoinSet;
use wacore_binary::Jid;
use whatsapp_rust::async_channel;
use whatsapp_rust::types::events::{ChannelEventHandler, Event};

use zap_motor_contrato::{ErroMotor, EventoMotor, ReceptorEventos, RelatorioSincronizacao};

use crate::chamadas::Ofertas;
use crate::eventos::converter_evento;
use crate::historico::Identidade;

/// De onde o esvaziador lê a identidade da conta a cada lote de histórico.
pub(crate) type FonteIdentidade = Box<dyn Fn() -> Identidade + Send + Sync>;

/// A consulta da lista de bloqueio que o esvaziador dispara a cada conexão.
pub(crate) type ConsultaBloqueio = Box<dyn Fn() -> ListaPendente + Send + Sync>;

/// A lista de bloqueio a caminho.
pub(crate) type ListaPendente = Pin<Box<dyn Future<Output = Result<Vec<Jid>, ErroMotor>> + Send>>;

/// Avisa o esvaziador do fim de uma ressincronização do app state.
#[derive(Debug, Clone)]
pub(crate) struct AvisoFim(mpsc::UnboundedSender<RelatorioSincronizacao>);

/// A tarefa que esvazia a fila; roda até o barramento fechar.
pub(crate) struct Esvaziador {
    eventos: async_channel::Receiver<Arc<Event>>,
    fins: mpsc::UnboundedReceiver<RelatorioSincronizacao>,
    receptor: Arc<dyn ReceptorEventos>,
    identidade: FonteIdentidade,
    bloqueio: ConsultaBloqueio,
    ofertas: Ofertas,
}

impl AvisoFim {
    /// Põe o [`EventoMotor::FimSincronizacaoAppState`] na fila.
    pub(crate) fn avisar(&self, relatorio: RelatorioSincronizacao) {
        if self.0.send(relatorio).is_err() {
            log::warn!("fim da ressincronização sem esvaziador: a fila já fechou");
        }
    }
}

impl Esvaziador {
    /// Entrega os eventos ao receptor, em ordem, até o barramento fechar a fila. Só a consulta de
    /// bloqueio da conexão mais recente entrega a lista; a pendente quando a fila fecha é
    /// abandonada.
    pub(crate) async fn esvaziar(mut self) {
        let mut fins_abertos = true;
        let mut consultas = JoinSet::new();
        loop {
            tokio::select! {
                biased;
                fim = self.fins.recv(), if fins_abertos => match fim {
                    Some(relatorio) => self.entregar_fim(relatorio),
                    None => fins_abertos = false,
                },
                consulta = consultas.join_next(), if !consultas.is_empty() => {
                    if let Some(evento) = consulta.and_then(lista_de_bloqueio) {
                        self.receptor.receber(evento);
                    }
                }
                evento = self.eventos.recv() => match evento {
                    Ok(evento) => {
                        self.entregar(&evento);
                        if matches!(*evento, Event::Connected(_)) {
                            // A consulta da conexão anterior, se ainda roda, é abandonada: a
                            // lista dela chegaria depois da nova e a sobrescreveria.
                            consultas.abort_all();
                            consultas.spawn((self.bloqueio)());
                        }
                    }
                    Err(_) => break,
                },
            }
        }
    }

    /// Entrega o fim de uma ressincronização depois de tudo o que já estava na fila.
    ///
    /// Quando `resync_app_state` volta, as mutações da sincronização já foram despachadas no
    /// barramento (`src/features/app_state_resync.rs:59-66`), e o despacho chama o handler na
    /// mesma tarefa, que enfileira sem esperar. Então o aviso de fim só é mandado depois de elas
    /// estarem na fila, e esvaziar a fila antes de entregar o fim põe o fim depois delas.
    fn entregar_fim(&self, relatorio: RelatorioSincronizacao) {
        while let Ok(evento) = self.eventos.try_recv() {
            self.entregar(&evento);
        }
        self.receptor
            .receber(EventoMotor::FimSincronizacaoAppState(relatorio));
    }

    fn entregar(&self, evento: &Event) {
        self.ofertas.observar(evento);
        if let Some(convertido) = converter_evento(evento, &*self.identidade) {
            self.receptor.receber(convertido);
        }
    }
}

/// Cria a fila: o handler a registrar no barramento do cliente, o aviso de fim de
/// ressincronização e o esvaziador, que precisa rodar numa tarefa.
pub(crate) fn criar_fila(
    receptor: Arc<dyn ReceptorEventos>,
    identidade: FonteIdentidade,
    bloqueio: ConsultaBloqueio,
    ofertas: Ofertas,
) -> (Arc<ChannelEventHandler>, AvisoFim, Esvaziador) {
    // `unbounded`: o `new()` guarda só 256 eventos e descarta o mais novo
    // (`wacore/src/types/events.rs:461-467`), e uma sincronização completa passa disso.
    let (entrada, eventos) = ChannelEventHandler::unbounded();
    let (aviso, fins) = mpsc::unbounded_channel();
    let esvaziador = Esvaziador {
        eventos,
        fins,
        receptor,
        identidade,
        bloqueio,
        ofertas,
    };
    (entrada, AvisoFim(aviso), esvaziador)
}

/// O evento da lista de bloqueio consultada. Falha da consulta (a conexão caiu logo depois de
/// abrir) fica só no log: a próxima conexão consulta de novo, e lista vazia no lugar dela
/// desbloquearia todos na tela. A consulta abandonada por uma conexão nova não entrega nada.
fn lista_de_bloqueio(
    consulta: Result<Result<Vec<Jid>, ErroMotor>, tokio::task::JoinError>,
) -> Option<EventoMotor> {
    match consulta {
        Ok(Ok(bloqueados)) => Some(EventoMotor::ListaDeBloqueio(bloqueados)),
        Ok(Err(erro)) => {
            log::warn!("lista de bloqueio não consultada ao conectar: {erro}");
            None
        }
        Err(erro) if erro.is_cancelled() => None,
        Err(erro) => {
            log::error!("a consulta da lista de bloqueio parou com erro: {erro}");
            None
        }
    }
}

#[cfg(test)]
pub(crate) mod tests {
    use std::sync::{Arc, Mutex};
    use std::time::Duration;

    use tokio::sync::mpsc;
    use wacore_binary::Jid;
    use whatsapp_rust::types::events::{Connected, Event, EventHandler, OfflineSyncCompleted};

    use zap_motor_contrato::{
        ColecaoAppState, ErroMotor, EventoMotor, ReceptorEventos, RelatorioSincronizacao,
    };

    use super::{ConsultaBloqueio, ListaPendente, criar_fila, lista_de_bloqueio};
    use crate::chamadas::Ofertas;
    use crate::historico::Identidade;

    /// Receptor que guarda os eventos na ordem em que chegaram.
    #[derive(Default)]
    pub(crate) struct ReceptorGravado(pub(crate) Mutex<Vec<EventoMotor>>);

    impl ReceptorEventos for ReceptorGravado {
        fn receber(&self, evento: EventoMotor) {
            self.0.lock().expect("trava do receptor").push(evento);
        }
    }

    /// Receptor que repassa cada evento a um canal, para o teste esperar pelo sinal.
    struct ReceptorAvisando(mpsc::UnboundedSender<EventoMotor>);

    impl ReceptorEventos for ReceptorAvisando {
        fn receber(&self, evento: EventoMotor) {
            self.0.send(evento).expect("o teste ainda escuta");
        }
    }

    /// Prazo generoso: o esvaziador termina quando a fila fecha, sem relógio no caminho.
    const TETO: Duration = Duration::from_secs(10);

    /// Consulta de bloqueio que devolve sempre a mesma lista.
    fn bloqueio_fixo(lista: Vec<Jid>) -> ConsultaBloqueio {
        Box::new(move || {
            let lista = lista.clone();
            Box::pin(async move { Ok(lista) })
        })
    }

    fn concluida(quantidade: i32) -> Arc<Event> {
        Arc::new(Event::OfflineSyncCompleted(
            OfflineSyncCompleted::builder().count(quantidade).build(),
        ))
    }

    fn esperada(quantidade: i32) -> EventoMotor {
        EventoMotor::SincronizacaoOfflineConcluida { quantidade }
    }

    #[tokio::test]
    async fn fila_entrega_mais_de_256_eventos_sem_perder_nenhum() {
        let receptor = Arc::new(ReceptorGravado::default());
        let (entrada, aviso, esvaziador) = criar_fila(
            receptor.clone(),
            Box::new(Identidade::default),
            bloqueio_fixo(Vec::new()),
            Ofertas::default(),
        );

        // O barramento chama o handler sem esperar o consumidor: tudo entra antes de esvaziar.
        for quantidade in 0..300 {
            entrada.handle_event(concluida(quantidade));
        }
        drop((entrada, aviso));
        tokio::time::timeout(TETO, esvaziador.esvaziar())
            .await
            .expect("o esvaziador terminou quando a fila fechou");

        let recebidos = receptor.0.lock().expect("trava do receptor").clone();
        assert_eq!(recebidos, (0..300).map(esperada).collect::<Vec<_>>());
    }

    #[tokio::test]
    async fn fim_da_ressincronizacao_chega_depois_dos_eventos_ja_despachados() {
        let receptor = Arc::new(ReceptorGravado::default());
        let (entrada, aviso, esvaziador) = criar_fila(
            receptor.clone(),
            Box::new(Identidade::default),
            bloqueio_fixo(Vec::new()),
            Ofertas::default(),
        );
        let relatorio = RelatorioSincronizacao {
            sincronizadas: vec![ColecaoAppState::RegularAlta],
            ..RelatorioSincronizacao::default()
        };

        // A ressincronização despacha as mutações no barramento e só então volta: o fim é
        // avisado depois delas, como faz `MotorWhatsApp::ressincronizar_app_state`.
        for quantidade in 1..=3 {
            entrada.handle_event(concluida(quantidade));
        }
        aviso.avisar(relatorio.clone());
        drop((entrada, aviso));
        tokio::time::timeout(TETO, esvaziador.esvaziar())
            .await
            .expect("o esvaziador terminou quando a fila fechou");

        let recebidos = receptor.0.lock().expect("trava do receptor").clone();
        assert_eq!(
            recebidos,
            vec![
                esperada(1),
                esperada(2),
                esperada(3),
                EventoMotor::FimSincronizacaoAppState(relatorio),
            ]
        );
    }

    #[tokio::test]
    async fn conexao_entrega_a_lista_de_bloqueio_depois_do_conectado() {
        let (avisos, mut recebidos) = mpsc::unbounded_channel();
        let bloqueado = Jid::pn("5562900000001");
        let (entrada, aviso, esvaziador) = criar_fila(
            Arc::new(ReceptorAvisando(avisos)),
            Box::new(Identidade::default),
            bloqueio_fixo(vec![bloqueado.clone()]),
            Ofertas::default(),
        );
        let tarefa = tokio::spawn(esvaziador.esvaziar());

        entrada.handle_event(Arc::new(Event::Connected(Connected::builder().build())));
        let mut eventos = Vec::new();
        while !matches!(eventos.last(), Some(EventoMotor::ListaDeBloqueio(_))) {
            let evento = tokio::time::timeout(TETO, recebidos.recv())
                .await
                .expect("a lista de bloqueio não chegou")
                .expect("o esvaziador ainda entrega");
            eventos.push(evento);
        }
        drop((entrada, aviso));
        tokio::time::timeout(TETO, tarefa)
            .await
            .expect("o esvaziador terminou quando a fila fechou")
            .expect("o esvaziador não entrou em pânico");

        assert_eq!(
            eventos,
            vec![
                EventoMotor::Conectado,
                EventoMotor::ListaDeBloqueio(vec![bloqueado])
            ]
        );
    }

    #[tokio::test]
    async fn nova_conexao_abandona_a_consulta_de_bloqueio_anterior() {
        let (avisos, mut recebidos) = mpsc::unbounded_channel();
        let velho = Jid::pn("5562900000001");
        let novo = Jid::pn("5562900000002");
        // A primeira consulta espera o teste soltar a lista velha; a segunda volta na hora.
        let (soltar_velha, velha) = tokio::sync::oneshot::channel::<Vec<Jid>>();
        let lista_nova = vec![novo.clone()];
        let pendentes = Mutex::new(vec![
            Box::pin(async move { Ok(lista_nova) }) as ListaPendente,
            Box::pin(async move { velha.await.map_err(|_| ErroMotor::Desconectado) }),
        ]);
        let consulta: ConsultaBloqueio = Box::new(move || {
            pendentes
                .lock()
                .expect("trava das consultas")
                .pop()
                .expect("consulta a mais")
        });
        let (entrada, aviso, esvaziador) = criar_fila(
            Arc::new(ReceptorAvisando(avisos)),
            Box::new(Identidade::default),
            consulta,
            Ofertas::default(),
        );
        let tarefa = tokio::spawn(esvaziador.esvaziar());

        entrada.handle_event(Arc::new(Event::Connected(Connected::builder().build())));
        entrada.handle_event(Arc::new(Event::Connected(Connected::builder().build())));
        let mut eventos = Vec::new();
        while !matches!(eventos.last(), Some(EventoMotor::ListaDeBloqueio(_))) {
            let evento = tokio::time::timeout(TETO, recebidos.recv())
                .await
                .expect("a lista de bloqueio não chegou")
                .expect("o esvaziador ainda entrega");
            eventos.push(evento);
        }
        // A consulta velha foi abandonada: o lado dela fecha sem o teste soltar a lista.
        let mut soltar_velha = soltar_velha;
        tokio::time::timeout(TETO, soltar_velha.closed())
            .await
            .expect("a consulta da conexão anterior continuou rodando");
        assert!(soltar_velha.send(vec![velho]).is_err());
        drop((entrada, aviso));
        tokio::time::timeout(TETO, tarefa)
            .await
            .expect("o esvaziador terminou quando a fila fechou")
            .expect("o esvaziador não entrou em pânico");

        assert_eq!(
            eventos,
            vec![
                EventoMotor::Conectado,
                EventoMotor::Conectado,
                EventoMotor::ListaDeBloqueio(vec![novo])
            ]
        );
        assert!(
            recebidos.try_recv().is_err(),
            "chegou evento depois da lista nova"
        );
    }

    #[test]
    fn consulta_de_bloqueio_que_falhou_nao_vira_lista_vazia() {
        assert_eq!(lista_de_bloqueio(Ok(Err(ErroMotor::Desconectado))), None);
        assert_eq!(
            lista_de_bloqueio(Ok(Ok(Vec::new()))),
            Some(EventoMotor::ListaDeBloqueio(Vec::new()))
        );
    }
}
