use std::collections::VecDeque;

/// Junta amostras que chegam em qualquer tamanho e as entrega em quadros de `tamanho`.
///
/// Guarda no máximo `maximo` quadros: acima disso descarta as amostras mais antigas, para o
/// atraso não crescer quando quem consome fica para trás.
#[derive(Debug)]
pub struct Enquadrador {
    tamanho: usize,
    maximo: usize,
    fila: VecDeque<i16>,
}

impl Enquadrador {
    /// Quadros de `tamanho` amostras, no máximo `maximo` guardados.
    ///
    /// # Panics
    ///
    /// Com `tamanho` ou `maximo` zero.
    #[must_use]
    pub fn novo(tamanho: usize, maximo: usize) -> Self {
        assert!(
            tamanho > 0 && maximo > 0,
            "quadro e limite maiores que zero"
        );
        Self {
            tamanho,
            maximo,
            fila: VecDeque::with_capacity(tamanho * maximo),
        }
    }

    /// Acrescenta amostras; passando do limite, as mais antigas saem.
    pub fn empurrar(&mut self, amostras: &[i16]) {
        self.fila.extend(amostras);
        let limite = self.tamanho * self.maximo;
        if self.fila.len() > limite {
            let sobra = self.fila.len() - limite;
            self.fila.drain(..sobra);
        }
    }

    /// O próximo quadro completo, quando há.
    pub fn proximo(&mut self) -> Option<Vec<i16>> {
        (self.fila.len() >= self.tamanho).then(|| self.fila.drain(..self.tamanho).collect())
    }

    /// Amostras guardadas que ainda não formam quadro, mais as dos quadros prontos.
    #[must_use]
    pub fn guardadas(&self) -> usize {
        self.fila.len()
    }
}
