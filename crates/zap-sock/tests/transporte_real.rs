//! O único teste sobre um socket Unix de verdade: envio com `Content-Length` e escuta SSE
//! `chunked`, com a parada soltando a leitura bloqueada no socket.
#![cfg(unix)]

use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::sync::mpsc;
use std::thread;
use std::time::Duration;

use zap_api::{Evento, PedidoEnvio, SoJid};
use zap_sock::{Cliente, Notificacao, Parada};

/// Teto para o que precisa acontecer logo; generoso para a máquina carregada.
const TETO: Duration = Duration::from_secs(10);

/// Lê o pedido até o fim do corpo e devolve o texto dele.
fn ler_pedido(conexao: &mut BufReader<UnixStream>) -> String {
    let mut pedido = String::new();
    let mut tamanho = 0;
    loop {
        let mut linha = String::new();
        conexao.read_line(&mut linha).unwrap();
        if let Some(valor) = linha.strip_prefix("Content-Length: ") {
            tamanho = valor.trim().parse().unwrap();
        }
        pedido.push_str(&linha);
        if linha == "\r\n" {
            break;
        }
    }
    let mut corpo = vec![0; tamanho];
    conexao.read_exact(&mut corpo).unwrap();
    pedido.push_str(&String::from_utf8(corpo).unwrap());
    pedido
}

#[test]
fn envio_e_escuta_pelo_socket_unix() {
    let pasta = tempfile::tempdir().unwrap();
    let caminho = pasta.path().join("zap.sock");
    let ouvinte = UnixListener::bind(&caminho).unwrap();
    let (pedidos, pedidos_recebidos) = mpsc::channel();
    let servidor = thread::spawn(move || {
        // Envio: resposta com Content-Length.
        let (conexao, _) = ouvinte.accept().unwrap();
        let mut conexao = BufReader::new(conexao);
        pedidos.send(ler_pedido(&mut conexao)).unwrap();
        let corpo = r#"{"id":"ID123","em":"2023-11-14T19:13:20-03:00"}"#;
        write!(
            conexao.get_mut(),
            "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\n\r\n{corpo}",
            corpo.len()
        )
        .unwrap();
        drop(conexao);
        // Escuta: SSE chunked, e a conexão fica aberta até o cliente desligar.
        let (conexao, _) = ouvinte.accept().unwrap();
        let mut conexao = BufReader::new(conexao);
        pedidos.send(ler_pedido(&mut conexao)).unwrap();
        let mut saida = conexao.get_ref();
        saida
            .write_all(b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nTransfer-Encoding: chunked\r\n\r\n")
            .unwrap();
        for pedaco in [
            ": conectado\n\n",
            "event: abrir\ndata: {\"jid\":\"g@g.us\"}\n\n",
        ] {
            write!(saida, "{:x}\r\n{pedaco}\r\n", pedaco.len()).unwrap();
        }
        let mut resto = Vec::new();
        // Volta quando a parada do cliente derruba a conexão.
        let _ = conexao.read_to_end(&mut resto);
    });

    let cliente = Cliente::new(&caminho).com_espera(TETO);
    let pedido = PedidoEnvio {
        para: "g1@g.us".to_owned(),
        texto: "Olá, \"mundo\"!\nação".to_owned(),
        ..PedidoEnvio::default()
    };
    let resposta = cliente.enviar(&pedido).unwrap();
    assert_eq!(resposta.id, "ID123");
    let recebido = pedidos_recebidos.recv_timeout(TETO).unwrap();
    assert!(
        recebido.starts_with("POST /enviar HTTP/1.1\r\n"),
        "{recebido}"
    );
    assert!(
        recebido.ends_with(&serde_json::to_string(&pedido).unwrap()),
        "{recebido}"
    );

    let parada = Parada::new();
    let (notificacoes, notificadas) = mpsc::channel();
    let (fim, terminou) = mpsc::channel();
    let escuta = {
        let parada = parada.clone();
        thread::spawn(move || {
            cliente.escutar(&parada, |n| {
                let resumo = match n {
                    Notificacao::Conectado => "conectado".to_owned(),
                    Notificacao::Evento(evento) => format!("{evento:?}"),
                    outra => format!("{outra:?}"),
                };
                notificacoes.send(resumo).unwrap();
            });
            fim.send(()).unwrap();
        })
    };
    assert_eq!(notificadas.recv_timeout(TETO).unwrap(), "conectado");
    let abrir = Evento::Abrir(SoJid {
        jid: "g@g.us".to_owned(),
    });
    assert_eq!(
        notificadas.recv_timeout(TETO).unwrap(),
        format!("{abrir:?}")
    );
    assert!(
        pedidos_recebidos
            .recv_timeout(TETO)
            .unwrap()
            .starts_with("GET /eventos HTTP/1.1\r\n")
    );

    parada.parar();
    terminou
        .recv_timeout(TETO)
        .expect("a parada deveria soltar a leitura bloqueada no socket");
    escuta.join().unwrap();
    servidor.join().unwrap();
}
