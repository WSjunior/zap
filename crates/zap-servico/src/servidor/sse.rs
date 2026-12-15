//! Os eventos em Server-Sent Events (`GET /eventos` e `GET /api/eventos`) e a contagem das abas
//! abertas da interface.

use std::sync::{Arc, Mutex, PoisonError};
use std::time::Duration;

use axum::body::{Body, Bytes};
use axum::http::{HeaderValue, header};
use axum::response::Response;
use tokio::time::{Interval, MissedTickBehavior};

use crate::eventos::{Assinatura, BUFFER_ASSINANTE, Publicador};

use super::foco::Foco;

/// Intervalo do `: ping`, que mantém a conexão viva e descobre o cliente que sumiu.
pub(super) const INTERVALO_PING: Duration = Duration::from_secs(25);

/// Quantas conexões da interface (`GET /api/eventos`) estão abertas. Quando a última fecha sem
/// avisar (janela encerrada, suspensão), o foco zera e a conta sai do "online".
#[derive(Clone)]
pub(super) struct Abas {
    abertas: Arc<Mutex<usize>>,
    foco: Foco,
}

/// Uma aba aberta: soltar fecha a aba.
struct Aba(Abas);

/// O estado do fluxo entre um quadro e o seguinte.
struct Fluxo {
    assinatura: Assinatura,
    ping: Interval,
    conectado: bool,
    _aba: Option<Aba>,
}

impl Abas {
    pub(super) fn novas(foco: Foco) -> Self {
        Self {
            abertas: Arc::default(),
            foco,
        }
    }

    fn abrir(&self) -> Aba {
        *self.travar() += 1;
        Aba(self.clone())
    }

    fn travar(&self) -> std::sync::MutexGuard<'_, usize> {
        // A trava só guarda o contador: um pânico no meio não deixa estado pela metade.
        self.abertas.lock().unwrap_or_else(PoisonError::into_inner)
    }
}

impl Drop for Aba {
    fn drop(&mut self) {
        let ultima = {
            let mut abertas = self.0.travar();
            *abertas = abertas.saturating_sub(1);
            *abertas == 0
        };
        if ultima {
            self.0.foco.definir("", false);
        }
    }
}

/// O fluxo de eventos; com `abas`, a conexão conta como uma aba aberta da interface.
///
/// Começa com `: conectado`, manda cada evento como `event:`/`data:` e um `: ping` a cada
/// [`INTERVALO_PING`]. O assinante que não esvaziar o buffer de [`BUFFER_ASSINANTE`] eventos é
/// desligado pelo publicador: o fluxo termina depois do que já estava no buffer, e a interface
/// reconecta e recarrega.
pub(super) fn fluxo(eventos: &Publicador, abas: Option<&Abas>) -> Response {
    let ping = tokio::time::Instant::now() + INTERVALO_PING;
    let mut ping = tokio::time::interval_at(ping, INTERVALO_PING);
    ping.set_missed_tick_behavior(MissedTickBehavior::Delay);
    let estado = Fluxo {
        assinatura: eventos.assinar(BUFFER_ASSINANTE),
        ping,
        conectado: false,
        _aba: abas.map(Abas::abrir),
    };
    let quadros = futures_util::stream::unfold(estado, |mut estado| async move {
        let quadro = proximo(&mut estado).await?;
        Some((
            Ok::<_, std::convert::Infallible>(Bytes::from(quadro)),
            estado,
        ))
    });
    let mut resposta = Response::new(Body::from_stream(quadros));
    let cabecalhos = resposta.headers_mut();
    cabecalhos.insert(
        header::CONTENT_TYPE,
        HeaderValue::from_static("text/event-stream"),
    );
    cabecalhos.insert(header::CACHE_CONTROL, HeaderValue::from_static("no-store"));
    cabecalhos.insert("x-accel-buffering", HeaderValue::from_static("no"));
    resposta
}

/// O próximo quadro do fluxo; `None` quando a assinatura fecha.
async fn proximo(estado: &mut Fluxo) -> Option<String> {
    if !estado.conectado {
        estado.conectado = true;
        return Some(": conectado\n\n".to_owned());
    }
    loop {
        tokio::select! {
            evento = estado.assinatura.receber() => {
                let evento = evento?;
                // O evento que não vira JSON é pulado.
                if let Ok(dados) = evento.dados() {
                    return Some(format!("event: {}\ndata: {dados}\n\n", evento.nome()));
                }
            }
            _ = estado.ping.tick() => return Some(": ping\n\n".to_owned()),
        }
    }
}
