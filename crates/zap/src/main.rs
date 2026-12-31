//! Binário `zap`: CLI do zapPessoal e o `serve` de cada conta (camada 3).
//!
//! Adaptador fino: lê os argumentos, chama o comando e devolve o código de saída. A decisão fica
//! no `zap-servico`, no `zap-historico` e no `zap-regras`; o motor é o `zap-motor`.

mod ajuda;
mod atualizar;
mod audio;
mod cli;
mod conexao;
mod contas;
mod duracao;
mod envio;
mod historico;
mod janela;
mod leitura;
mod mime;
mod motor;
mod pareamento;
mod pastas;
mod ponte;
mod qr;
mod servico;
mod servicos;
mod socket;
mod sql;
mod sql_formato;
#[cfg(test)]
mod testes;
mod texto;

use std::io::Write as _;

use crate::cli::Contexto;
use crate::socket::SocketUnix;

fn main() {
    // O journald já registra o horário: o log sai só com a mensagem, na saída de erro. O zbus
    // registra cada chamada do D-Bus em info, e a bandeja recebe várias por clique.
    let filtro = env_logger::Env::default().default_filter_or("info,zbus=warn,tracing::span=warn");
    env_logger::Builder::from_env(filtro)
        .format(|saida, registro| writeln!(saida, "{}", registro.args()))
        .init();
    let argumentos: Vec<String> = std::env::args().collect();
    let ambiente = |nome: &str| std::env::var(nome).ok();
    let (mut entrada, mut saida, mut erro) =
        (std::io::stdin(), std::io::stdout(), std::io::stderr());
    let mut ctx = Contexto {
        entrada: &mut entrada,
        saida: &mut saida,
        erro: &mut erro,
        ambiente: &ambiente,
        socket: &SocketUnix,
        #[cfg(not(windows))]
        systemctl: &contas::systemctl,
        #[cfg(windows)]
        systemctl: &servicos::controlar,
        executavel: std::env::current_exe().ok(),
    };
    let codigo = cli::executar(&argumentos, &mut ctx);
    // A saída padrão pode ter ficado no buffer; o `exit` não roda os destrutores.
    let _ = saida.flush();
    std::process::exit(codigo);
}
