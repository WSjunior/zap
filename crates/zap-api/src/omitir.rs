//! Predicados do `skip_serializing_if`: o campo sai do JSON quando tem o valor zero do tipo.
//! Texto, lista e mapa usam o `is_empty` do próprio tipo, e `Option` usa o `Option::is_none`.

/// Omite o `bool` falso. A referência vem do `skip_serializing_if`.
pub(crate) fn falso(valor: &bool) -> bool {
    !*valor
}

/// Omite o número zero.
pub(crate) fn zero<T: Default + PartialEq>(valor: &T) -> bool {
    *valor == T::default()
}
