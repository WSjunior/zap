//! Imagem na área de transferência. O GPUI só oferece texto no Wayland: a imagem vai pelo
//! `wl-copy` (Wayland) ou pelo `xclip` (X11), em PNG, o formato que os outros programas colam.

use std::io::Write as _;
use std::process::{Command, Stdio};

use gpui::ImageFormat;

/// A imagem pronta para colar: PNG quando dá para converter; senão, a original com o tipo dela.
pub(crate) fn para_colar(formato: ImageFormat, bytes: &[u8]) -> (Vec<u8>, &'static str) {
    if formato == ImageFormat::Png {
        return (bytes.to_vec(), "image/png");
    }
    let mut png = Vec::new();
    let convertida = image::load_from_memory(bytes).is_ok_and(|i| {
        i.write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .is_ok()
    });
    if convertida {
        (png, "image/png")
    } else {
        (bytes.to_vec(), formato.mime_type())
    }
}

/// O programa que põe a imagem na área de transferência desta sessão gráfica.
fn comando(wayland: bool, mime: &str) -> Vec<String> {
    let partes: &[&str] = if wayland {
        &["wl-copy", "--type", mime]
    } else {
        &["xclip", "-selection", "clipboard", "-t", mime, "-i"]
    };
    partes.iter().map(|p| (*p).to_owned()).collect()
}

/// Copia a imagem; o erro diz o que faltou (programa ausente ou falha dele).
pub(crate) fn copiar(formato: ImageFormat, bytes: &[u8]) -> Result<(), String> {
    let (dados, mime) = para_colar(formato, bytes);
    let wayland = std::env::var_os("WAYLAND_DISPLAY").is_some();
    let cmd = comando(wayland, mime);
    let mut filho = Command::new(&cmd[0])
        .args(&cmd[1..])
        .stdin(Stdio::piped())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .map_err(|e| format!("{} não encontrado ({e})", cmd[0]))?;
    filho
        .stdin
        .take()
        .ok_or_else(|| format!("{} sem entrada", cmd[0]))?
        .write_all(&dados)
        .map_err(|e| e.to_string())?;
    let saida = filho.wait().map_err(|e| e.to_string())?;
    if saida.success() {
        Ok(())
    } else {
        Err(format!("{} falhou ({saida})", cmd[0]))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    const ASSINATURA_PNG: &[u8] = b"\x89PNG\r\n\x1a\n";

    fn jpeg() -> Vec<u8> {
        let mut bytes = Vec::new();
        image::RgbImage::from_pixel(4, 3, image::Rgb([200, 30, 60]))
            .write_to(
                &mut std::io::Cursor::new(&mut bytes),
                image::ImageFormat::Jpeg,
            )
            .expect("jpeg de teste");
        bytes
    }

    #[test]
    fn jpeg_vira_png_do_mesmo_tamanho() {
        let (png, mime) = para_colar(ImageFormat::Jpeg, &jpeg());
        assert_eq!(mime, "image/png");
        assert!(png.starts_with(ASSINATURA_PNG), "PNG");
        let i = image::load_from_memory(&png).expect("PNG legível");
        assert_eq!((i.width(), i.height()), (4, 3));
    }

    #[test]
    fn png_passa_sem_conversao() {
        let original = [ASSINATURA_PNG, b"resto"].concat();
        assert_eq!(
            para_colar(ImageFormat::Png, &original),
            (original.clone(), "image/png")
        );
    }

    #[test]
    fn formato_que_nao_converte_vai_com_o_proprio_tipo() {
        let (dados, mime) = para_colar(ImageFormat::Webp, b"RIFF....WEBP");
        assert_eq!(dados, b"RIFF....WEBP");
        assert_eq!(mime, "image/webp");
    }

    #[test]
    fn wayland_usa_wl_copy_e_x11_usa_xclip() {
        assert_eq!(
            comando(true, "image/png"),
            ["wl-copy", "--type", "image/png"]
        );
        assert_eq!(
            comando(false, "image/png"),
            ["xclip", "-selection", "clipboard", "-t", "image/png", "-i"]
        );
    }
}
