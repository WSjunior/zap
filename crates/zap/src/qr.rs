//! `zap qr`: o QR code da conexão como imagem, para um programa que não fala a API. É o que o
//! instalador do Windows (`instalador/zap.iss`) mostra: ele roda este comando e relê a pasta.
//!
//! Na `--pasta` ficam o `estado.txt`, com uma palavra do [`Andamento`], e as imagens. Com o QR
//! code na tela, a palavra vem com o nome do arquivo (`qr qr-2.bmp`): cada QR code sai num arquivo
//! novo, e quem lê nunca pega uma imagem pela metade. O comando acaba quando a conta conecta (0),
//! quando os QR codes vencem sem leitura (1, com `vencido` no arquivo) ou na falha (1, com
//! `erro`); rodar de novo pede outros.

use std::fs;
use std::io;
use std::path::{Path, PathBuf};
use std::time::Duration;

use clap::Parser;
use qrcode::{Color, EcLevel, QrCode};

use zap_api::EstadoConexao;

use crate::cli::{Contexto, ErroCli, ErroDeFlag, analisar, pasta_de};
use crate::pastas::caminhos_conta;
use crate::socket::Socket;

/// Quanto cada pedido espera o serviço aparecer: na primeira instalação ele ainda está subindo.
const ESPERA_SERVICO: Duration = Duration::from_secs(60);
/// De quanto em quanto tempo o estado da conta é relido.
const INTERVALO: Duration = Duration::from_millis(500);
/// A margem clara em volta do QR code, em módulos (a da norma).
const MARGEM: usize = 4;

/// `zap qr`: grava o QR code da conexão e o andamento dela numa pasta.
#[derive(Debug, Parser)]
struct ArgsQr {
    /// Onde gravar o estado.txt e as imagens.
    #[arg(long)]
    pasta: PathBuf,
    /// O maior lado da imagem, em pixels.
    #[arg(long, default_value_t = 300)]
    lado: usize,
    /// Conta a conectar.
    #[arg(long, default_value = "pessoal", allow_hyphen_values = true)]
    conta: String,
    /// Pasta de dados.
    #[arg(long, allow_hyphen_values = true)]
    data: Option<PathBuf>,
}

/// Em que ponto está a conexão da conta.
#[derive(Debug, Clone, PartialEq, Eq)]
enum Andamento {
    /// O QR code foi pedido e ainda não chegou.
    Preparando,
    Qr(String),
    /// Os QR codes acabaram sem leitura, ou o WhatsApp recusou a conexão.
    Vencido,
    /// O celular aceitou, e a conta está conectando.
    Conectando,
    Conectado,
}

impl Andamento {
    fn de(estado: &EstadoConexao) -> Self {
        match &estado.pareamento {
            None if estado.conectado => Self::Conectado,
            None => Self::Conectando,
            Some(p) if p.confirmado => Self::Conectando,
            Some(p) if p.qr_vencido => Self::Vencido,
            Some(p) if p.qr.is_empty() => Self::Preparando,
            Some(p) => Self::Qr(p.qr.clone()),
        }
    }
}

/// # Errors
///
/// O serviço que não responde, os QR codes vencidos e a falha ao gravar na pasta.
pub(crate) fn comando(argumentos: &[String], ctx: &mut Contexto<'_>) -> Result<(), ErroCli> {
    let args: ArgsQr = analisar("qr", argumentos, ErroDeFlag::Sair, ctx)?;
    let conta = caminhos_conta(&pasta_de(args.data, ctx), &args.conta)?;
    let conectou = acompanhar(ctx.socket, &conta.socket, &args.pasta, args.lado, &|| {
        std::thread::sleep(INTERVALO);
    });
    match conectou {
        Ok(true) => Ok(()),
        Ok(false) => Err(ErroCli::Mensagem(
            "o QR code venceu sem ser lido; rode de novo para gerar outro".to_owned(),
        )),
        Err(erro) => {
            // A falha pode ser da própria pasta: a mensagem do comando é a primeira.
            let _ = gravar_estado(&args.pasta, "erro");
            Err(erro)
        }
    }
}

/// Grava cada passo da conexão na `pasta`; diz se a conta conectou (`false`: os QR codes
/// venceram).
fn acompanhar(
    servico: &dyn Socket,
    socket: &Path,
    pasta: &Path,
    lado: usize,
    pausa: &dyn Fn(),
) -> Result<bool, ErroCli> {
    gravar_estado(pasta, "preparando")?;
    let mut atual = Andamento::de(&servico.estado(socket, ESPERA_SERVICO)?);
    if matches!(atual, Andamento::Preparando | Andamento::Vencido) {
        servico.pedir_qr(socket)?;
        // O vencido lido antes do pedido é da rodada anterior.
        atual = Andamento::Preparando;
    }
    let mut imagens = 0;
    loop {
        let palavra = match &atual {
            Andamento::Preparando => "preparando".to_owned(),
            Andamento::Qr(texto) => {
                imagens += 1;
                let nome = format!("qr-{imagens}.bmp");
                fs::write(pasta.join(&nome), imagem(texto, lado)?)?;
                format!("qr {nome}")
            }
            Andamento::Vencido => "vencido".to_owned(),
            Andamento::Conectando => "conectando".to_owned(),
            Andamento::Conectado => "conectado".to_owned(),
        };
        gravar_estado(pasta, &palavra)?;
        match atual {
            Andamento::Conectado => return Ok(true),
            Andamento::Vencido => return Ok(false),
            _ => {}
        }
        atual = loop {
            pausa();
            let novo = Andamento::de(&servico.estado(socket, ESPERA_SERVICO)?);
            if novo != atual {
                break novo;
            }
        };
    }
}

/// Troca o `estado.txt` de uma vez, para quem lê não pegar o texto pela metade.
fn gravar_estado(pasta: &Path, palavra: &str) -> io::Result<()> {
    let novo = pasta.join("estado.novo");
    fs::write(&novo, palavra)?;
    fs::rename(novo, pasta.join("estado.txt"))
}

/// O QR code de `texto` num BMP preto e branco com a margem, no maior tamanho que cabe em `lado`
/// com todos os módulos iguais.
fn imagem(texto: &str, lado: usize) -> Result<Vec<u8>, ErroCli> {
    // O mesmo nível de correção da janela.
    let codigo = QrCode::with_error_correction_level(texto, EcLevel::L)
        .map_err(|erro| ErroCli::Mensagem(format!("o QR code não pôde ser desenhado: {erro}")))?;
    let modulos = codigo.width();
    let total = modulos + 2 * MARGEM;
    let escala = (lado / total).max(1);
    let pixels = total * escala;
    let escuro = |x: usize, y: usize| {
        let dentro = |p: usize| (p / escala).checked_sub(MARGEM).filter(|m| *m < modulos);
        matches!((dentro(x), dentro(y)), (Some(x), Some(y)) if codigo[(x, y)] == Color::Dark)
    };
    // 1 bit por pixel, com cada linha completada até 4 bytes.
    let linha = pixels.div_ceil(32) * 4;
    let medida = |valor: usize| {
        u32::try_from(valor)
            .map(u32::to_le_bytes)
            .map_err(|_| ErroCli::Mensagem("o lado da imagem é grande demais".to_owned()))
    };
    /// Os dois cabeçalhos e a paleta de duas cores.
    const CABECALHO: usize = 14 + 40 + 8;
    let mut bmp = Vec::with_capacity(CABECALHO + linha * pixels);
    bmp.extend_from_slice(b"BM");
    bmp.extend(medida(CABECALHO + linha * pixels)?);
    bmp.extend([0; 4]);
    bmp.extend(medida(CABECALHO)?);
    bmp.extend(medida(40)?);
    bmp.extend(medida(pixels)?);
    bmp.extend(medida(pixels)?);
    bmp.extend(1u16.to_le_bytes());
    bmp.extend(1u16.to_le_bytes());
    // Sem compressão, com o tamanho e a resolução no padrão e as duas cores da paleta.
    bmp.extend([0; 24]);
    bmp.extend([0xff, 0xff, 0xff, 0, 0, 0, 0, 0]);
    // O BMP guarda as linhas de baixo para cima.
    for y in (0..pixels).rev() {
        let mut bytes = vec![0u8; linha];
        for x in (0..pixels).filter(|x| escuro(*x, y)) {
            bytes[x / 8] |= 0x80 >> (x % 8);
        }
        bmp.extend(bytes);
    }
    Ok(bmp)
}

#[cfg(test)]
mod tests {
    use std::cell::RefCell;
    use std::sync::Mutex;

    use zap_api::EstadoPareamento;

    use super::*;
    use crate::testes::SocketFalso;

    fn pareando(mudar: impl FnOnce(&mut EstadoPareamento)) -> EstadoConexao {
        let mut pareamento = EstadoPareamento::default();
        mudar(&mut pareamento);
        EstadoConexao {
            pareamento: Some(pareamento),
            ..EstadoConexao::default()
        }
    }

    fn com_qr(texto: &str) -> EstadoConexao {
        pareando(|p| p.qr = texto.to_owned())
    }

    /// Roda o acompanhamento com os `estados` do serviço, um por leitura, e devolve o resultado,
    /// o que passou pelo `estado.txt` e quantas vezes o QR code foi pedido.
    fn rodar(estados: Vec<EstadoConexao>) -> (bool, Vec<String>, usize) {
        let pasta = tempfile::tempdir().expect("pasta");
        let socket = SocketFalso {
            estados: Mutex::new(estados.into()),
            ..SocketFalso::default()
        };
        let vistos = RefCell::new(Vec::new());
        let ler = || {
            let texto = fs::read_to_string(pasta.path().join("estado.txt")).expect("estado");
            if let Some(imagem) = texto.strip_prefix("qr ") {
                assert!(pasta.path().join(imagem).is_file(), "{imagem}");
            }
            vistos.borrow_mut().push(texto);
        };
        let conectou = acompanhar(&socket, Path::new("zap.sock"), pasta.path(), 300, &ler)
            .expect("acompanhou");
        ler();
        let pedidos = *socket.pedidos_qr.lock().expect("pedidos");
        (conectou, vistos.into_inner(), pedidos)
    }

    #[test]
    fn cada_qr_code_vira_uma_imagem_ate_a_conta_conectar() {
        let (conectou, vistos, pedidos) = rodar(vec![
            pareando(|_| {}),
            com_qr("2@um"),
            com_qr("2@dois"),
            pareando(|p| p.confirmado = true),
            EstadoConexao {
                conectado: true,
                ..EstadoConexao::default()
            },
        ]);
        assert!(conectou);
        assert_eq!(
            vistos,
            [
                "preparando",
                "qr qr-1.bmp",
                "qr qr-2.bmp",
                "conectando",
                "conectado"
            ]
        );
        assert_eq!(pedidos, 1);
    }

    #[test]
    fn conta_ja_conectada_nao_pede_qr_code() {
        let (conectou, vistos, pedidos) = rodar(vec![EstadoConexao {
            conectado: true,
            ..EstadoConexao::default()
        }]);
        assert!(conectou);
        assert_eq!((vistos, pedidos), (vec!["conectado".to_owned()], 0));
    }

    #[test]
    fn rodar_de_novo_depois_de_vencer_pede_outro_e_o_vencido_novo_acaba() {
        let vencido = || pareando(|p| p.qr_vencido = true);
        let (conectou, vistos, pedidos) = rodar(vec![vencido(), com_qr("2@um"), vencido()]);
        assert!(!conectou);
        assert_eq!(vistos, ["preparando", "qr qr-1.bmp", "vencido"]);
        assert_eq!(pedidos, 1);
    }

    #[test]
    fn servico_fora_do_ar_fica_no_estado_como_erro() {
        let pasta = tempfile::tempdir().expect("pasta");
        let caminho = pasta.path().to_str().expect("caminho em UTF-8");
        let socket = SocketFalso {
            fora: true,
            ..SocketFalso::default()
        };
        let r = crate::testes::rodar(
            &["qr", "--pasta", caminho, "--data", caminho],
            "",
            &[],
            &socket,
        );
        assert_eq!(r.codigo, 1, "{r:?}");
        let estado = fs::read_to_string(pasta.path().join("estado.txt")).expect("estado");
        assert_eq!(estado, "erro");
    }

    #[test]
    fn imagem_tem_modulos_inteiros_e_margem_clara() {
        // Versão 1: 21 módulos e a margem de 4 de cada lado, 29; em 100 pixels cabem 3 por módulo.
        let bmp = imagem("ZAP", 100).expect("imagem");
        let numero =
            |em: usize| u32::from_le_bytes(bmp[em..em + 4].try_into().expect("4 bytes")) as usize;
        let (dados, lado) = (numero(10), numero(18));
        assert_eq!((&bmp[..2], numero(2), lado), (&b"BM"[..], bmp.len(), 87));
        let linha = lado.div_ceil(32) * 4;
        let escuro = |x: usize, y: usize| {
            bmp[dados + (lado - 1 - y) * linha + x / 8] & (0x80 >> (x % 8)) != 0
        };
        // O canto do localizador começa logo depois da margem de 12 pixels.
        assert!(!escuro(11, 12) && !escuro(12, 11) && escuro(12, 12));
        // A borda de 7 módulos acaba em 12 + 21.
        assert!(escuro(32, 12) && !escuro(33, 12));
        // O canto de baixo à direita não tem localizador, e o de baixo à esquerda tem.
        assert!(escuro(12, 74) && !escuro(12, 75));
    }
}
