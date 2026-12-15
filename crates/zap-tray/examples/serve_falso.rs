//! `zap serve` de mentira para a prova do tray, sem WhatsApp nem contas de verdade.
//!
//! Uso: `cargo run -p zap-tray --example serve_falso -- <pasta>`.
//!
//! Cria em `<pasta>` um `historico.db` cifrado (chave em `<pasta>/chave`) com uma conversa
//! fictícia de três mensagens não lidas e atende o socket `<pasta>/zap.sock`: `GET /status`,
//! `GET` e `POST /anonimo`, `POST /lida`, `POST /abrir` e `GET /eventos`. Em cada conexão ao
//! `/eventos`, manda `: conectado`, 2 s depois um evento `mensagem` novo da conversa e outro a
//! cada 15 s.

use std::io::{BufRead, BufReader, Read, Write};
use std::os::unix::net::{UnixListener, UnixStream};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU32, Ordering};
use std::time::Duration;

use zap_api::MensagemUI;
use zap_historico::{Chave, Conversa, Historico, Mensagem};

const CONVERSA: &str = "5511900000001@s.whatsapp.net";

static SEQUENCIA: AtomicU32 = AtomicU32::new(0);

fn main() -> Result<(), Box<dyn std::error::Error>> {
    let pasta = PathBuf::from(std::env::args().nth(1).ok_or("informe a pasta")?);
    std::fs::create_dir_all(&pasta)?;
    preparar_historico(&pasta)?;
    let socket = pasta.join("zap.sock");
    let _ = std::fs::remove_file(&socket);
    let ouvinte = UnixListener::bind(&socket)?;
    println!("serve falso em {}", socket.display());
    for conexao in ouvinte.incoming() {
        let conexao = conexao?;
        std::thread::spawn(move || {
            if let Err(erro) = atender(conexao) {
                eprintln!("conexão: {erro}");
            }
        });
    }
    Ok(())
}

fn preparar_historico(pasta: &Path) -> Result<(), Box<dyn std::error::Error>> {
    let caminho = pasta.join("historico.db");
    let chave = Chave::carregar_ou_criar(&pasta.join("chave"), &caminho)?;
    let historico = Historico::abrir(&caminho, &chave)?;
    historico.salvar_conversa(&Conversa {
        jid: CONVERSA.to_owned(),
        nome: "Prova do tray".to_owned(),
        ..Conversa::default()
    })?;
    let agora = jiff::Timestamp::now().as_second();
    for (i, texto) in ["primeira", "segunda", "terceira"].into_iter().enumerate() {
        historico.salvar_mensagem(&Mensagem {
            conversa: CONVERSA.to_owned(),
            id: format!("PROVA-ANTIGA-{i}"),
            remetente: CONVERSA.to_owned(),
            em: agora - 60,
            tipo: "texto".to_owned(),
            texto: format!("mensagem {texto}"),
            ..Mensagem::default()
        })?;
    }
    Ok(())
}

fn atender(conexao: UnixStream) -> std::io::Result<()> {
    let mut leitor = BufReader::new(conexao.try_clone()?);
    let mut linha = String::new();
    leitor.read_line(&mut linha)?;
    let mut partes = linha.split_whitespace();
    let metodo = partes.next().unwrap_or("").to_owned();
    let rota = partes.next().unwrap_or("").to_owned();
    let mut tamanho = 0usize;
    loop {
        let mut cabecalho = String::new();
        leitor.read_line(&mut cabecalho)?;
        let cabecalho = cabecalho.trim_end();
        if cabecalho.is_empty() {
            break;
        }
        if let Some((nome, valor)) = cabecalho.split_once(':')
            && nome.eq_ignore_ascii_case("content-length")
        {
            tamanho = valor.trim().parse().unwrap_or(0);
        }
    }
    let mut corpo = vec![0; tamanho];
    leitor.read_exact(&mut corpo)?;
    println!("{metodo} {rota} {}", String::from_utf8_lossy(&corpo));
    let mut conexao = conexao;
    match (metodo.as_str(), rota.as_str()) {
        ("GET", "/eventos") => eventos(&mut conexao),
        ("GET", "/status") => json(&mut conexao, r#"{"conectado":true}"#),
        ("GET", "/anonimo") => json(&mut conexao, r#"{"ligado":false}"#),
        ("POST", "/anonimo") => {
            let ligado = String::from_utf8_lossy(&corpo).contains("true");
            json(&mut conexao, &format!(r#"{{"ligado":{ligado}}}"#))
        }
        ("POST", "/lida" | "/abrir") => json(&mut conexao, r#"{"ok":true}"#),
        _ => conexao
            .write_all(b"HTTP/1.1 404 Not Found\r\nContent-Length: 0\r\nConnection: close\r\n\r\n"),
    }
}

fn json(conexao: &mut UnixStream, corpo: &str) -> std::io::Result<()> {
    write!(
        conexao,
        "HTTP/1.1 200 OK\r\nContent-Type: application/json\r\nContent-Length: {}\r\nConnection: close\r\n\r\n{corpo}",
        corpo.len()
    )
}

fn eventos(conexao: &mut UnixStream) -> std::io::Result<()> {
    conexao.write_all(
        b"HTTP/1.1 200 OK\r\nContent-Type: text/event-stream\r\nConnection: close\r\n\r\n: conectado\n\n",
    )?;
    // Uma mensagem nova 2 s depois de conectar e outra a cada 15 s, com o fluxo aberto como o
    // do serve de verdade.
    std::thread::sleep(Duration::from_secs(2));
    loop {
        let n = SEQUENCIA.fetch_add(1, Ordering::Relaxed);
        let mensagem = MensagemUI {
            conversa: CONVERSA.to_owned(),
            id: format!("PROVA-{}-{n}", std::process::id()),
            remetente: CONVERSA.to_owned(),
            tipo: "texto".to_owned(),
            texto: format!("Mensagem fictícia {n} para conferir a notificação do tray em Rust"),
            em: jiff::Timestamp::now().as_second(),
            ..MensagemUI::default()
        };
        let dados = serde_json::to_string(&mensagem).map_err(std::io::Error::other)?;
        write!(conexao, "event: mensagem\ndata: {dados}\n\n")?;
        conexao.flush()?;
        std::thread::sleep(Duration::from_secs(15));
    }
}
