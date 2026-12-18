//! Ícones embutidos no binário: o cinza sem conexão, o base sem não lidas e um por contagem, de 1
//! a 99 e "99+".

#[cfg(unix)]
use ksni::Icon;

/// Monta a tabela dos ícones de 1 a 99 a partir dos números.
macro_rules! contadores {
    ($($n:literal)*) => {
        [$(include_bytes!(concat!("../icones/n", stringify!($n), ".png"))),*]
    };
}

/// O ícone do zap, mostrado também nas notificações.
pub const ICONE_BASE: &[u8] = include_bytes!("../icones/base.png");

const CINZA: &[u8] = include_bytes!("../icones/cinza.png");
const MAIS_DE_99: &[u8] = include_bytes!("../icones/n99mais.png");
/// `CONTADORES[n - 1]` é o ícone de `n` não lidas (`icones/n<n>.png`).
const CONTADORES: [&[u8]; 99] = contadores!(1 2 3 4 5 6 7 8 9 10 11 12 13 14 15 16 17 18 19 20 21 22 23 24 25 26 27 28 29 30 31 32 33 34 35 36 37 38 39 40 41 42 43 44 45 46 47 48 49 50 51 52 53 54 55 56 57 58 59 60 61 62 63 64 65 66 67 68 69 70 71 72 73 74 75 76 77 78 79 80 81 82 83 84 85 86 87 88 89 90 91 92 93 94 95 96 97 98 99);

/// Ícone da bandeja num instante.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Icone {
    /// Sem conexão com o `zap serve`.
    Cinza,
    /// Conectado, com o total de mensagens não lidas.
    Contador(i64),
}

impl Icone {
    /// O PNG do ícone.
    pub(crate) fn png(self) -> &'static [u8] {
        match self {
            Icone::Cinza => CINZA,
            Icone::Contador(n) if n > 99 => MAIS_DE_99,
            Icone::Contador(n) if n > 0 => CONTADORES[usize::try_from(n - 1).unwrap_or(0)],
            Icone::Contador(_) => ICONE_BASE,
        }
    }
}

/// Decodifica o PNG em RGBA de 8 bits.
pub(crate) fn rgba(png: &[u8]) -> Result<image::RgbaImage, image::ImageError> {
    Ok(image::load_from_memory_with_format(png, image::ImageFormat::Png)?.into_rgba8())
}

/// Converte o PNG no pixmap do StatusNotifierItem (ARGB32 em ordem de rede).
#[cfg(unix)]
pub(crate) fn pixmap(png: &[u8]) -> Result<Icon, image::ImageError> {
    let imagem = rgba(png)?;
    let (largura, altura) = imagem.dimensions();
    let mut data = imagem.into_raw();
    for pixel in data.as_chunks_mut::<4>().0 {
        // RGBA → ARGB: o alfa passa para a frente.
        pixel.rotate_right(1);
    }
    Ok(Icon {
        width: i32::try_from(largura).unwrap_or(i32::MAX),
        height: i32::try_from(altura).unwrap_or(i32::MAX),
        data,
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn contador_escolhe_o_png_do_go() {
        assert!(Icone::Cinza.png() == include_bytes!("../icones/cinza.png"));
        assert!(Icone::Contador(0).png() == include_bytes!("../icones/base.png"));
        assert!(Icone::Contador(1).png() == include_bytes!("../icones/n1.png"));
        assert!(Icone::Contador(57).png() == include_bytes!("../icones/n57.png"));
        assert!(Icone::Contador(99).png() == include_bytes!("../icones/n99.png"));
        assert!(Icone::Contador(100).png() == include_bytes!("../icones/n99mais.png"));
    }

    #[cfg(unix)]
    #[test]
    fn pixmap_troca_rgba_por_argb() {
        let mut png = Vec::new();
        let imagem = image::RgbaImage::from_raw(2, 1, vec![10, 20, 30, 255, 1, 2, 3, 0])
            .expect("imagem 2x1");
        imagem
            .write_to(&mut std::io::Cursor::new(&mut png), image::ImageFormat::Png)
            .expect("PNG");
        let icone = pixmap(&png).expect("pixmap");
        assert_eq!((icone.width, icone.height), (2, 1));
        assert_eq!(icone.data, vec![255, 10, 20, 30, 0, 1, 2, 3]);
    }

    #[test]
    fn icones_embutidos_tem_64_por_64() {
        let icone = rgba(Icone::Contador(5).png()).expect("RGBA");
        assert_eq!(
            (icone.width(), icone.height(), icone.as_raw().len()),
            (64, 64, 64 * 64 * 4)
        );
    }
}
