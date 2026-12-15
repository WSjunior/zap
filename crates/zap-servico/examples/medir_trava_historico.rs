//! Mede quanto tempo a trava do histórico fica presa num `salvar_lote` grande enquanto outra
//! thread lê a lista de conversas, como o `serve` faz durante a sincronização do histórico.
//!
//! Monta um histórico cifrado temporário com cerca de 62 mil mensagens, abre uma thread que lê
//! `listar_conversas` sem parar e grava um lote de 1 mil e outro de 10 mil mensagens novas. Mede
//! com a leitura na mesma conexão da gravação e na conexão só de leitura que o `Servico` abre.
//! Para cada lote, imprime a duração do `salvar_lote` (o tempo em que a trava da escrita fica
//! presa) e a maior espera de uma leitura que se sobrepôs a ele.
//!
//! Rodar da raiz do workspace, com as dependências otimizadas:
//!
//! ```text
//! cargo run --release -p zap-servico --example medir_trava_historico
//! ```

use std::error::Error;
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::thread;
use std::time::{Duration, Instant};

use zap_historico::{Chave, Conversa, Historico, Mensagem};

/// Mensagens da base, perto das do histórico de uma conta real.
const MENSAGENS_BASE: usize = 62_000;

/// Conversas em que as mensagens se espalham.
const CONVERSAS: usize = 600;

/// Tamanho de cada lote da carga inicial.
const LOTE_CARGA: usize = 1_000;

/// Os lotes medidos.
const LOTES_MEDIDOS: [usize; 2] = [1_000, 10_000];

/// Leituras que se sobrepuseram a uma gravação e o tempo da mais lenta.
#[derive(Default)]
struct Leituras {
    quantidade: usize,
    maior: Duration,
}

fn main() -> Result<(), Box<dyn Error>> {
    let pasta = tempfile::tempdir()?;
    let chave = Chave::de_bytes([0x5a; 32]);
    let caminho = pasta.path().join("historico.db");
    let historico = Arc::new(Historico::abrir(&caminho, &chave)?);

    let inicio = Instant::now();
    carregar(&historico)?;
    println!(
        "base: {MENSAGENS_BASE} mensagens em {CONVERSAS} conversas, montada em {:.1} s",
        inicio.elapsed().as_secs_f64()
    );

    let sozinha = Instant::now();
    let resumos = historico.listar_conversas(false)?.len();
    println!(
        "listar_conversas sem disputa: {} ms ({resumos} conversas)",
        sozinha.elapsed().as_millis()
    );

    let leitura = Arc::new(Historico::abrir_leitura(&caminho, &chave)?);
    let mut proximo = MENSAGENS_BASE;
    for (conexao, leitor) in [
        ("mesma conexão", &historico),
        ("conexão de leitura", &leitura),
    ] {
        for tamanho in LOTES_MEDIDOS {
            let lote = mensagens(proximo, tamanho);
            proximo += tamanho;
            let (gravacao, leituras) = medir_lote(&historico, leitor, &lote)?;
            println!(
                "{conexao}: salvar_lote de {tamanho} prendeu a escrita por {} ms; {} leituras \
                 durante a gravação, a mais lenta levou {} ms",
                gravacao.as_millis(),
                leituras.quantidade,
                leituras.maior.as_millis()
            );
        }
    }
    Ok(())
}

/// Grava as conversas e a base em lotes, como uma sincronização do histórico.
fn carregar(historico: &Historico) -> Result<(), Box<dyn Error>> {
    for indice in 0..CONVERSAS {
        historico.salvar_conversa(&Conversa {
            jid: jid_da_conversa(indice),
            nome: format!("Conversa {indice}"),
            ..Conversa::default()
        })?;
    }
    for inicio in (0..MENSAGENS_BASE).step_by(LOTE_CARGA) {
        let tamanho = LOTE_CARGA.min(MENSAGENS_BASE - inicio);
        historico.salvar_lote(&mensagens(inicio, tamanho), None)?;
    }
    Ok(())
}

/// Grava o lote pela `escrita` enquanto outra thread lê a lista de conversas sem parar pelo
/// `leitor`, e devolve a duração da gravação e as leituras que se sobrepuseram a ela.
fn medir_lote(
    escrita: &Historico,
    leitor: &Arc<Historico>,
    lote: &[Mensagem],
) -> Result<(Duration, Leituras), Box<dyn Error>> {
    let parar = Arc::new(AtomicBool::new(false));
    let leitor = {
        let historico = Arc::clone(leitor);
        let parar = Arc::clone(&parar);
        thread::spawn(
            move || -> Result<Vec<(Instant, Instant)>, zap_historico::ErroHistorico> {
                let mut leituras = Vec::new();
                while !parar.load(Ordering::Acquire) {
                    let inicio = Instant::now();
                    historico.listar_conversas(false)?;
                    leituras.push((inicio, Instant::now()));
                }
                Ok(leituras)
            },
        )
    };

    // Deixa o leitor entrar no laço antes de gravar.
    escrita.listar_conversas(false)?;
    let inicio = Instant::now();
    let resultado = escrita.salvar_lote(lote, None);
    let fim = Instant::now();
    parar.store(true, Ordering::Release);
    let leituras = leitor
        .join()
        .map_err(|_| "a thread de leitura entrou em pânico")??;
    resultado?;

    let sobrepostas: Vec<Duration> = leituras
        .iter()
        .filter(|(comeco, termino)| *comeco < fim && *termino > inicio)
        .map(|(comeco, termino)| termino.duration_since(*comeco))
        .collect();
    let leituras = Leituras {
        quantidade: sobrepostas.len(),
        maior: sobrepostas.into_iter().max().unwrap_or_default(),
    };
    Ok((fim.duration_since(inicio), leituras))
}

/// Mensagens de texto com IDs a partir de `inicio`, espalhadas pelas conversas, cada uma um
/// segundo depois da anterior.
fn mensagens(inicio: usize, quantidade: usize) -> Vec<Mensagem> {
    (inicio..inicio + quantidade)
        .map(|numero| {
            let conversa = jid_da_conversa(numero % CONVERSAS);
            let de_mim = numero % 3 == 0;
            Mensagem {
                remetente: if de_mim {
                    "5562900000000@s.whatsapp.net".to_owned()
                } else {
                    conversa.clone()
                },
                conversa,
                id: format!("3EB0{numero:016X}"),
                de_mim,
                em: 1_700_000_000 + i64::try_from(numero).unwrap_or(i64::MAX),
                tipo: "texto".to_owned(),
                texto: format!(
                    "Mensagem {numero}: combinado, a gente se fala amanhã depois do almoço."
                ),
                estado: if de_mim { "lida" } else { "" }.to_owned(),
                ..Mensagem::default()
            }
        })
        .collect()
}

/// JID de telefone da conversa de índice dado.
fn jid_da_conversa(indice: usize) -> String {
    format!("55629{indice:08}@s.whatsapp.net")
}
