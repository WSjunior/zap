//! As páginas de um PDF desenhadas em imagem, para o visualizador.

use std::panic::{AssertUnwindSafe, catch_unwind};
use std::sync::Arc;

use gpui::RenderImage;
use hayro::hayro_interpret::InterpreterSettings;
use hayro::hayro_syntax::{DecryptionError, LoadPdfError, Pdf};
use hayro::vello_cpu::color::palette::css::WHITE;
use hayro::{PixmapSettings, RenderCache, RenderSettings, render};

/// O maior PDF que o visualizador abre: ele fica inteiro na memória.
pub(crate) const MAIOR_PDF: u64 = 100_000_000;
/// O maior lado de uma página desenhada, em pixels (até 64 MB por página).
const MAIOR_LADO: f32 = 4096.;

#[derive(Debug, Clone, Copy, PartialEq, Eq, thiserror::Error)]
pub(crate) enum ErroPdf {
    #[error("O arquivo não é um PDF ou está danificado.")]
    Danificado,
    #[error("O PDF está protegido por senha.")]
    ComSenha,
}

/// Um PDF aberto. Os clones são o mesmo documento, para desenhar fora da thread da tela.
#[derive(Clone)]
pub(crate) struct Documento(Arc<Pdf>);

/// Lê o documento, sem desenhar nada. Num arquivo grande leva tempo: chame fora da thread da tela.
pub(crate) fn abrir(bytes: Vec<u8>) -> Result<Documento, ErroPdf> {
    // O arquivo vem de fora: o que derrubar o leitor conta como danificado.
    let pdf = catch_unwind(|| Pdf::new(bytes))
        .map_err(|_| ErroPdf::Danificado)?
        .map_err(|e| match e {
            LoadPdfError::Decryption(
                DecryptionError::PasswordProtected | DecryptionError::UnsupportedAlgorithm,
            ) => ErroPdf::ComSenha,
            _ => ErroPdf::Danificado,
        })?;
    if pdf.pages().is_empty() {
        return Err(ErroPdf::Danificado);
    }
    Ok(Documento(Arc::new(pdf)))
}

impl Documento {
    /// Largura e altura de cada página, em pontos e já girada. Há ao menos uma.
    pub(crate) fn tamanhos(&self) -> Vec<(f32, f32)> {
        self.0
            .pages()
            .iter()
            .map(|p| p.render_dimensions())
            .collect()
    }

    /// A página (a primeira é a zero) com esta largura em pixels, ou menor se um lado passar de
    /// [`MAIOR_LADO`]. Chame fora da thread da tela.
    pub(crate) fn desenhar(&self, pagina: usize, largura: u32) -> Option<Arc<RenderImage>> {
        let (l, a, mut pixels) =
            catch_unwind(AssertUnwindSafe(|| self.pixels(pagina, largura))).ok()??;
        // O GPUI espera BGRA.
        for p in pixels.as_chunks_mut::<4>().0 {
            p.swap(0, 2);
        }
        let imagem = image::RgbaImage::from_raw(l, a, pixels)?;
        Some(Arc::new(RenderImage::new(smallvec::smallvec![
            image::Frame::new(imagem)
        ])))
    }

    /// Largura, altura e os pixels em RGBA, sobre o branco.
    fn pixels(&self, pagina: usize, largura: u32) -> Option<(u32, u32, Vec<u8>)> {
        let pagina = self.0.pages().get(pagina)?;
        let tamanho = pagina.render_dimensions();
        let (l, a) = medida(tamanho, largura);
        // O hayro descarta a fração do lado: a sobra garante o pixel inteiro.
        let escala = |pixels: u16, pontos: f32| (f32::from(pixels) + 0.01) / pontos;
        let imagem = render(
            pagina,
            &RenderCache::new(),
            &InterpreterSettings::default(),
            &RenderSettings::default(),
            &PixmapSettings {
                x_scale: escala(l, tamanho.0),
                y_scale: escala(a, tamanho.1),
                bg_color: WHITE,
            },
        );
        Some((
            imagem.width().into(),
            imagem.height().into(),
            imagem.data_as_u8_slice().to_vec(),
        ))
    }
}

/// Os lados em pixels da página com esta largura, na proporção dela e dentro do limite.
fn medida((l, a): (f32, f32), largura: u32) -> (u16, u16) {
    let escala = (largura as f32 / l).min(MAIOR_LADO / l.max(a));
    let lado = |pontos: f32| (pontos * escala).round().clamp(1., MAIOR_LADO) as u16;
    (lado(l), lado(a))
}

#[cfg(test)]
mod testes {
    use super::*;

    /// Um PDF com uma página de cada tamanho, com a metade esquerda vermelha. `extra` entra no
    /// fim do arquivo (a cifra).
    fn montar(tamanhos: &[(u32, u32)], extra: &str) -> Vec<u8> {
        let filhas: String = (0..tamanhos.len())
            .map(|i| format!("{} 0 R ", 3 + i * 2))
            .collect();
        let mut objetos = vec![
            "<< /Type /Catalog /Pages 2 0 R >>".to_owned(),
            format!(
                "<< /Type /Pages /Kids [{filhas}] /Count {} >>",
                tamanhos.len()
            ),
        ];
        for (i, (l, a)) in tamanhos.iter().enumerate() {
            let desenho = format!("1 0 0 rg 0 0 {} {a} re f", l / 2);
            objetos.push(format!(
                "<< /Type /Page /Parent 2 0 R /MediaBox [0 0 {l} {a}] /Resources << >> \
                 /Contents {} 0 R >>",
                4 + i * 2
            ));
            objetos.push(format!(
                "<< /Length {} >>\nstream\n{desenho}\nendstream",
                desenho.len()
            ));
        }
        let mut pdf = "%PDF-1.4\n".to_owned();
        let mut tabela = "0000000000 65535 f \n".to_owned();
        for (i, objeto) in objetos.iter().enumerate() {
            tabela += &format!("{:010} 00000 n \n", pdf.len());
            pdf += &format!("{} 0 obj\n{objeto}\nendobj\n", i + 1);
        }
        let (quantos, onde) = (objetos.len() + 1, pdf.len());
        pdf += &format!(
            "xref\n0 {quantos}\n{tabela}trailer\n<< /Size {quantos} /Root 1 0 R {extra} >>\n\
             startxref\n{onde}\n%%EOF\n"
        );
        pdf.into_bytes()
    }

    #[test]
    fn pagina_sai_na_largura_pedida_e_em_bgra() {
        let pdf = abrir(montar(&[(200, 100), (100, 300)], "")).expect("um PDF");
        assert_eq!(pdf.tamanhos(), [(200., 100.), (100., 300.)]);
        let segunda = pdf.desenhar(1, 50).expect("a segunda página");
        let lados = segunda.size(0);
        assert_eq!((lados.width.0, lados.height.0), (50, 150));
        let bytes = segunda.as_bytes(0).expect("um quadro");
        let cor = |x: usize, y: usize| &bytes[(y * 50 + x) * 4..][..4];
        assert_eq!(cor(10, 75), [0, 0, 255, 255], "o vermelho da esquerda");
        assert_eq!(cor(40, 75), [255; 4], "o papel");
        assert!(pdf.desenhar(2, 50).is_none());
    }

    #[test]
    fn pagina_enorme_para_no_limite_na_mesma_proporcao() {
        assert_eq!(medida((200., 100.), 1000), (1000, 500));
        assert_eq!(medida((200., 100.), u32::MAX), (4096, 2048));
        assert_eq!(medida((100., 400.), 2000), (1024, 4096));
        assert_eq!(medida((1., 14_400.), 800), (1, 4096));
    }

    #[test]
    fn danificado_e_com_senha_tem_erros_diferentes() {
        let erro = |bytes: &[u8]| abrir(bytes.to_vec()).err();
        assert_eq!(erro(b""), Some(ErroPdf::Danificado));
        assert_eq!(erro(b"PK\x03\x04"), Some(ErroPdf::Danificado));
        assert_eq!(
            erro(b"%PDF-1.4\n1 0 obj\n<< /Type /Cat"),
            Some(ErroPdf::Danificado)
        );
        let zeros = "00".repeat(32);
        let cifra = format!(
            "/ID [<00> <00>] /Encrypt << /Filter /Standard /V 1 /R 2 /P -4 /O <{zeros}> \
             /U <{zeros}> >>"
        );
        assert_eq!(
            erro(&montar(&[(200, 100)], &cifra)),
            Some(ErroPdf::ComSenha)
        );
    }
}
