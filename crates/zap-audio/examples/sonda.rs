//! Confere o áudio das ligações nesta máquina: abre o microfone e o alto-falante padrão, conta
//! os quadros do microfone por 2 segundos e mostra o nível. O alto-falante recebe silêncio.
//!
//! `cargo run -p zap-audio --example sonda`

use std::time::{Duration, Instant};

fn main() {
    let (canais, sessao) = match zap_audio::abrir() {
        Ok(aberto) => aberto,
        Err(erro) => {
            eprintln!("o áudio não abriu: {erro}");
            std::process::exit(1);
        }
    };
    let inicio = Instant::now();
    let (mut quadros, mut pico) = (0_u32, 0_i16);
    while inicio.elapsed() < Duration::from_secs(2) {
        let _ = canais.alto_falante.try_send(vec![0; 320]);
        while let Ok(quadro) = canais.microfone.try_recv() {
            assert_eq!(quadro.len(), 960, "quadro de 60 ms a 16 kHz");
            quadros += 1;
            pico = pico.max(quadro.iter().map(|a| a.saturating_abs()).max().unwrap_or(0));
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    drop(sessao);
    println!("{quadros} quadros do microfone em 2 s (esperado perto de 33), pico {pico}");
}
