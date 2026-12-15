//! Comparação de nomes sem diferenciar acento, maiúscula e espaços repetidos.

use unicode_normalization::UnicodeNormalization as _;
use unicode_properties::{GeneralCategory, UnicodeGeneralCategory as _};

/// Tira os acentos (decompõe e remove as marcas sem espaço), junta os espaços e passa para
/// minúsculas.
pub(crate) fn normalizar(texto: &str) -> String {
    let sem_acento: String = texto
        .nfd()
        .filter(|c| c.general_category() != GeneralCategory::NonspacingMark)
        .nfc()
        .collect();
    sem_acento
        .split_whitespace()
        .collect::<Vec<_>>()
        .join(" ")
        .to_lowercase()
}
