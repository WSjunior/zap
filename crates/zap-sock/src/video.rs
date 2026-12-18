//! O WebSocket `GET /chamadas/video`: o vídeo já comprimido entre a janela e o serviço.
//!
//! Uma thread só conduz a conexão: manda o que chega no canal e lê com um prazo curto
//! ([`ESPERA_LEITURA`]), para nenhum dos dois sentidos esperar o outro.

use std::io;
use std::net::Shutdown;
use std::sync::mpsc::{Receiver, TryRecvError};
use std::time::Duration;

use tungstenite::{Message, WebSocket};

use zap_api::{AvisoVideo, desembrulhar_recebido, embrulhar_camera};

use crate::Cliente;
use crate::erro::ErroSock;
use crate::fluxo::{self, Fluxo};

/// Quanto a leitura espera antes de voltar a mandar o que a janela tem.
pub const ESPERA_LEITURA: Duration = Duration::from_millis(5);

/// Da janela ao serviço.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum ParaVideo {
    /// Um quadro da câmera: o tempo de captura (90 kHz) e a access unit H.264 Annex-B.
    Camera { tempo: u32, dados: Vec<u8> },
    /// O decodificador perdeu um quadro: pede um quadro-chave ao outro lado.
    PedirQuadroChave,
}

/// Do serviço à janela.
#[derive(Debug, Clone, PartialEq, Eq)]
pub enum DoVideo {
    /// Um quadro do outro lado, com a orientação da câmera dele (0 a 3, em quartos de volta).
    Quadro {
        chave: bool,
        orientacao: u8,
        dados: Vec<u8>,
    },
    /// O outro lado pediu um quadro-chave à câmera.
    QuadroChave,
}

/// A conexão aberta com o vídeo da chamada.
pub struct ConexaoVideo {
    ws: WebSocket<Fluxo>,
}

/// Fecha a conexão de outra thread: a [`ConexaoVideo::rodar`] em andamento volta.
#[derive(Debug)]
pub struct Encerrador(Fluxo);

impl Encerrador {
    pub fn encerrar(&self) {
        let _ = self.0.shutdown(Shutdown::Both);
    }
}

impl Cliente {
    /// Conecta ao vídeo da chamada em andamento.
    ///
    /// # Errors
    ///
    /// [`ErroSock::ServicoFora`] sem o serviço, [`ErroSock::Servidor`] (409) sem chamada de vídeo
    /// ou com outra janela conectada, e [`ErroSock::Conexao`] na falha do aperto de mão.
    pub fn conectar_video(&self) -> Result<ConexaoVideo, ErroSock> {
        let socket = self.socket();
        let stream = fluxo::conectar(socket).map_err(|origem| ErroSock::ServicoFora {
            socket: socket.display().to_string(),
            origem,
        })?;
        ConexaoVideo::abrir(stream)
    }
}

impl ConexaoVideo {
    fn abrir(stream: Fluxo) -> Result<Self, ErroSock> {
        let (ws, _) =
            tungstenite::client("ws://zap/chamadas/video", stream).map_err(|e| match e {
                tungstenite::HandshakeError::Failure(tungstenite::Error::Http(resposta)) => {
                    let corpo = resposta.body().as_deref().unwrap_or_default();
                    ErroSock::Servidor {
                        status: resposta.status().as_u16(),
                        erro: serde_json::from_slice::<serde_json::Value>(corpo)
                            .ok()
                            .and_then(|v| v["erro"].as_str().map(str::to_owned))
                            .unwrap_or_else(|| String::from_utf8_lossy(corpo).into_owned()),
                    }
                }
                outro => ErroSock::Conexao(io::Error::other(outro.to_string())),
            })?;
        ws.get_ref()
            .set_read_timeout(Some(ESPERA_LEITURA))
            .map_err(ErroSock::Conexao)?;
        Ok(Self { ws })
    }

    /// O [`Encerrador`] desta conexão.
    ///
    /// # Errors
    ///
    /// [`ErroSock::Conexao`] quando o sistema não duplica o socket.
    pub fn encerrador(&self) -> Result<Encerrador, ErroSock> {
        self.ws
            .get_ref()
            .try_clone()
            .map(Encerrador)
            .map_err(ErroSock::Conexao)
    }

    /// Conduz a conexão até ela fechar: manda o que chega em `para` e entrega a `ao_receber`
    /// cada quadro e aviso do serviço. O fim de `para` (a janela soltou o canal) fecha a conexão.
    ///
    /// # Errors
    ///
    /// [`ErroSock::Conexao`] quando a conexão cai no meio.
    pub fn rodar(
        mut self,
        para: &Receiver<ParaVideo>,
        mut ao_receber: impl FnMut(DoVideo),
    ) -> Result<(), ErroSock> {
        let mut fechando = false;
        loop {
            while !fechando {
                let mensagem = match para.try_recv() {
                    Ok(ParaVideo::Camera { tempo, dados }) => {
                        Message::Binary(embrulhar_camera(tempo, &dados).into())
                    }
                    Ok(ParaVideo::PedirQuadroChave) => {
                        let aviso = AvisoVideo {
                            pedir_quadro_chave: true,
                            ..AvisoVideo::default()
                        };
                        Message::Text(serde_json::to_string(&aviso)?.into())
                    }
                    Err(TryRecvError::Empty) => break,
                    Err(TryRecvError::Disconnected) => {
                        fechando = true;
                        Message::Close(None)
                    }
                };
                self.ws.write(mensagem).map_err(falha)?;
            }
            if let Err(e) = self.ws.flush() {
                if fechou(&e) {
                    return Ok(());
                }
                if !espera(&e) {
                    return Err(falha(e));
                }
            }
            match self.ws.read() {
                Ok(Message::Binary(dados)) => {
                    if let Some((chave, orientacao, dados)) = desembrulhar_recebido(&dados) {
                        ao_receber(DoVideo::Quadro {
                            chave,
                            orientacao,
                            dados: dados.to_vec(),
                        });
                    }
                }
                Ok(Message::Text(texto)) => {
                    let aviso: AvisoVideo =
                        serde_json::from_str(texto.as_str()).unwrap_or_default();
                    if aviso.quadro_chave {
                        ao_receber(DoVideo::QuadroChave);
                    }
                }
                Ok(_) => {}
                Err(e) if espera(&e) => {}
                Err(e) if fechou(&e) => return Ok(()),
                // Já fechando, o serviço pode largar o socket sem responder.
                Err(_) if fechando => return Ok(()),
                Err(e) => return Err(falha(e)),
            }
        }
    }
}

/// O prazo curto da leitura venceu: nada chegou ainda.
fn espera(e: &tungstenite::Error) -> bool {
    matches!(e, tungstenite::Error::Io(io) if matches!(io.kind(), io::ErrorKind::WouldBlock | io::ErrorKind::TimedOut))
}

fn fechou(e: &tungstenite::Error) -> bool {
    matches!(
        e,
        tungstenite::Error::ConnectionClosed | tungstenite::Error::AlreadyClosed
    )
}

fn falha(e: tungstenite::Error) -> ErroSock {
    match e {
        tungstenite::Error::Io(io) => ErroSock::Conexao(io),
        outro => ErroSock::Conexao(io::Error::other(outro.to_string())),
    }
}

#[cfg(all(test, unix))]
mod tests {
    use std::sync::mpsc;
    use std::thread;

    use zap_api::embrulhar_recebido;

    use std::os::unix::net::UnixStream;

    use super::*;

    /// O transporte do vídeo num par de sockets de verdade: o servidor do teste aceita o aperto
    /// de mão, manda um quadro e um pedido de quadro-chave, lê a câmera e o pedido da janela e
    /// fecha quando a janela solta o canal.
    #[test]
    fn video_websocket_leva_e_traz_e_fecha_com_o_canal() {
        let (janela, servico) = UnixStream::pair().expect("par de sockets");
        let servidor = thread::spawn(move || {
            let mut ws = tungstenite::accept(servico).expect("aperto de mão");
            ws.send(Message::Binary(embrulhar_recebido(true, 3, b"AU").into()))
                .expect("quadro");
            ws.send(Message::Text(r#"{"quadroChave":true}"#.into()))
                .expect("aviso");
            let mut lidas = Vec::new();
            loop {
                // Ao ler o fechamento, o tungstenite responde; a leitura seguinte encerra.
                match ws.read() {
                    Ok(Message::Close(_)) => {}
                    Ok(m) => lidas.push(m),
                    Err(_) => break,
                }
            }
            lidas
        });
        let conexao = ConexaoVideo::abrir(janela).expect("conexão");
        let (para, canal) = mpsc::channel();
        let mut para = Some(para);
        let mut recebidas = Vec::new();

        conexao
            .rodar(&canal, |m| {
                recebidas.push(m);
                // Com os dois recebidos, a janela manda os dela e solta o canal: a conexão fecha.
                if recebidas.len() == 2
                    && let Some(para) = para.take()
                {
                    para.send(ParaVideo::Camera {
                        tempo: 9000,
                        dados: b"CAM".to_vec(),
                    })
                    .expect("câmera");
                    para.send(ParaVideo::PedirQuadroChave).expect("pedido");
                }
            })
            .expect("rodar até fechar");

        assert_eq!(
            recebidas,
            [
                DoVideo::Quadro {
                    chave: true,
                    orientacao: 3,
                    dados: b"AU".to_vec()
                },
                DoVideo::QuadroChave
            ]
        );
        assert_eq!(
            servidor.join().expect("servidor"),
            [
                Message::Binary(embrulhar_camera(9000, b"CAM").into()),
                Message::Text(r#"{"pedirQuadroChave":true}"#.into())
            ]
        );
    }
}
