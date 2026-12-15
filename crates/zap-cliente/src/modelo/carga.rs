//! Peças comuns das telas novas: o estado de uma consulta, a rajada de pedidos e o tom de um
//! texto.

/// Estado de uma consulta ao serviço que a tela mostra.
#[derive(Debug, Clone, PartialEq)]
pub(crate) enum Carga<T> {
    Carregando,
    Falhou(String),
    Pronta(T),
}

/// Uma rajada de pedidos da mesma consulta (as teclas de uma busca): cada pedido novo passa a
/// vez dos anteriores, e só o último, depois da espera, vira consulta ao serviço.
#[derive(Debug, Default)]
pub(crate) struct Rajada {
    vez: u64,
}

impl Rajada {
    /// Registra um pedido novo e devolve a vez dele.
    pub(crate) fn nova(&mut self) -> u64 {
        self.vez += 1;
        self.vez
    }

    /// Se `vez` ainda é a do último pedido.
    pub(crate) fn ultima(&self, vez: u64) -> bool {
        vez == self.vez
    }
}

/// Cor de um texto de estado, traduzida pela tela para o tema.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Tom {
    Normal,
    Destaque,
    Secundario,
    Perigo,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn so_o_ultimo_pedido_da_rajada_vale() {
        let mut rajada = Rajada::default();
        let primeiro = rajada.nova();
        let segundo = rajada.nova();
        assert!(!rajada.ultima(primeiro));
        assert!(rajada.ultima(segundo));
    }
}
