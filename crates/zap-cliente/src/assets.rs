//! Arquivos embutidos no binário: as fontes Roboto e JetBrains Mono (OFL) e os ícones SVG.
//!
//! Os ícones `ms-*` são os Material Symbols Rounded do pacote `@material-symbols/svg-400` 0.51.0
//! (Apache-2.0, texto em `assets/icones/LICENSE-material-symbols.txt`), copiados sem alteração; os
//! `zp-*` são desenhados para o cliente com formas geométricas simples (a ponta do balão, o
//! indicador girando, os balões de conversa, o status, os canais, as comunidades, as figurinhas, os
//! tiques e a dobra e as marcas das folhas de documento, entre outros).
//! O fundo da conversa (`imagens/fundo-conversa.webp`) também é desenho próprio, gerado pelo
//! `scripts/fundo-conversa.py`.

use std::borrow::Cow;

use gpui::{AssetSource, SharedString};
use rust_embed::RustEmbed;

#[derive(RustEmbed)]
#[folder = "assets"]
#[include = "icones/*.svg"]
#[include = "fontes/*.ttf"]
#[include = "imagens/*"]
pub(crate) struct Assets;

impl AssetSource for Assets {
    fn load(&self, path: &str) -> gpui::Result<Option<Cow<'static, [u8]>>> {
        Ok(Self::get(path).map(|f| f.data))
    }

    fn list(&self, path: &str) -> gpui::Result<Vec<SharedString>> {
        Ok(Self::iter()
            .filter(|p| p.starts_with(path))
            .map(SharedString::from)
            .collect())
    }
}

/// Bytes das fontes embutidas, para `TextSystem::add_fonts`.
pub(crate) fn fontes() -> Vec<Cow<'static, [u8]>> {
    Assets::iter()
        .filter(|p| p.starts_with("fontes/"))
        .filter_map(|p| Assets::get(&p).map(|f| f.data))
        .collect()
}

/// Família de texto da interface (a Roboto do WhatsApp Web, lev. §8 Tipografia). Os arquivos
/// embutidos foram renomeados para "Zap Roboto" (versão modificada pela OFL): com o nome original,
/// uma Roboto antiga instalada no sistema (Condensed, Black) vencia no casamento por família.
const FONTE: &str = "Zap Roboto";

/// Família dos emojis: a Noto Color Emoji, ajustada pelo `scripts/fonte-emoji.sh`.
const FONTE_EMOJI: &str = "Zap Emoji";

/// A fonte das telas, com o emoji colorido na reserva. Sem ela, o gpui no Linux procura o emoji
/// antes na DejaVu Sans, que tem boa parte deles em preto e branco.
pub(crate) fn fonte_da_tela() -> gpui::Font {
    let mut fonte = gpui::font(FONTE);
    fonte.fallbacks = Some(gpui::FontFallbacks::from_fonts(vec![
        FONTE_EMOJI.to_owned(),
    ]));
    fonte
}

/// Família de largura fixa, para o código de conexão da conta.
pub(crate) const FONTE_MONO: &str = "JetBrains Mono";

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn todo_icone_usado_existe() {
        for nome in crate::ui::icone::Icone::todos() {
            let caminho = nome.caminho();
            assert!(Assets::get(caminho).is_some(), "ícone ausente: {caminho}");
        }
    }

    #[test]
    fn fontes_embutidas() {
        // Cinco da Roboto, a JetBrains Mono e a dos emojis.
        assert_eq!(fontes().len(), 7);
    }
}
