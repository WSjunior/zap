//! O socket de verdade, uma vez: o servidor atende pelo `zap-sock`, com permissão 0600, recusa
//! um segundo servidor no mesmo socket e uma segunda instância na mesma pasta, e sobe por cima
//! de um socket órfão.

use std::os::unix::fs::PermissionsExt as _;
use std::path::PathBuf;
use std::time::Duration;

use tokio::sync::oneshot;

use zap_api::PedidoEnvio;
use zap_servico::{ErroSocket, Escuta, travar_instancia};
use zap_sock::Cliente;

use crate::rotas::AmbienteRotas;

/// Teto da espera pelo servidor encerrar.
const TETO: Duration = Duration::from_secs(5);

/// Roda a chamada bloqueante do cliente fora do runtime.
async fn bloqueando<T: Send + 'static>(f: impl FnOnce() -> T + Send + 'static) -> T {
    tokio::task::spawn_blocking(f)
        .await
        .expect("tarefa do cliente")
}

#[tokio::test]
async fn socket_atende_pelo_zap_sock_com_permissao_e_trava() {
    let pasta = tempfile::tempdir().expect("pasta");
    let caminho: PathBuf = pasta.path().join("zap.sock");
    {
        let orfao = std::os::unix::net::UnixListener::bind(&caminho).expect("socket órfão");
        drop(orfao);
    }
    assert!(caminho.exists(), "o socket órfão fica no disco");

    let trava = travar_instancia(pasta.path()).expect("trava");
    let segunda = travar_instancia(pasta.path());
    assert_eq!(
        segunda.map(|_| ()).map_err(|e| e.to_string()),
        Err(format!(
            "outro zap serve ou zap pair já está usando {} (pare o serviço com `systemctl --user stop zap`)",
            pasta.path().display()
        )),
        "segunda instância na mesma pasta"
    );

    let escuta = Escuta::abrir(&caminho, &trava)
        .await
        .expect("sobe por cima do socket órfão");
    let modo = std::fs::metadata(&caminho)
        .expect("socket")
        .permissions()
        .mode();
    assert_eq!(modo & 0o777, 0o600, "permissão do socket");

    let mut ambiente = AmbienteRotas::novo();
    let (parar, encerrar) = oneshot::channel::<()>();
    let servidor = tokio::spawn(ambiente.servidor().servir(escuta, async move {
        let _ = encerrar.await;
    }));

    let cliente = Cliente::new(&caminho);
    let status = bloqueando({
        let cliente = cliente.clone();
        move || cliente.status()
    })
    .await;
    assert!(status.expect("status pelo socket"), "conectado");
    let resposta = bloqueando(move || {
        cliente.enviar(&PedidoEnvio {
            para: "120363000000000001@g.us".to_owned(),
            texto: "oi pelo socket".to_owned(),
            ..PedidoEnvio::default()
        })
    })
    .await
    .expect("envio pelo socket");
    assert_eq!(resposta.id, "NOVA1");

    let outra = Escuta::abrir(&caminho, &trava).await;
    assert!(
        matches!(&outra, Err(ErroSocket::JaEscutando(c)) if *c == caminho),
        "{outra:?}"
    );
    assert_eq!(
        outra.map(|_| ()).map_err(|e| e.to_string()),
        Err(format!(
            "já existe um zap serve escutando em {}",
            caminho.display()
        ))
    );

    parar.send(()).expect("servidor vivo");
    tokio::time::timeout(TETO, servidor)
        .await
        .expect("o servidor encerra")
        .expect("tarefa do servidor")
        .expect("servir sem erro");
    assert!(!caminho.exists(), "o socket sai do disco ao encerrar");
    drop(trava);
    travar_instancia(pasta.path()).expect("a trava solta ao sair");
}
