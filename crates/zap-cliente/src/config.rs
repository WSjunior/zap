//! Preferências do cliente, guardadas em `~/.config/zap-cliente/config.json`.

use std::path::PathBuf;

use serde::{Deserialize, Serialize};

use crate::tema::Aparencia;

#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub(crate) enum EscolhaTema {
    #[default]
    Sistema,
    Claro,
    Escuro,
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(default)]
pub(crate) struct Config {
    pub tema: EscolhaTema,
    /// Enter envia (Shift+Enter quebra a linha); desligado, Ctrl+Enter envia.
    pub enter_envia: bool,
    pub emojis_recentes: Vec<String>,
    pub largura_lista: f32,
}

impl Default for Config {
    fn default() -> Self {
        Self {
            tema: EscolhaTema::Sistema,
            enter_envia: true,
            emojis_recentes: Vec::new(),
            largura_lista: 440.,
        }
    }
}

impl Config {
    fn caminho() -> Option<PathBuf> {
        dirs::config_dir().map(|d| d.join("zap-cliente").join("config.json"))
    }

    pub(crate) fn carregar() -> Self {
        Self::caminho()
            .and_then(|c| std::fs::read(c).ok())
            .and_then(|b| serde_json::from_slice(&b).ok())
            .unwrap_or_default()
    }

    pub(crate) fn salvar(&self) {
        let Some(caminho) = Self::caminho() else {
            return;
        };
        if let Some(pasta) = caminho.parent()
            && let Err(e) = std::fs::create_dir_all(pasta)
        {
            log::warn!("config: {e}");
            return;
        }
        match serde_json::to_vec_pretty(self) {
            Ok(b) => {
                if let Err(e) = std::fs::write(&caminho, b) {
                    log::warn!("config: {e}");
                }
            }
            Err(e) => log::warn!("config: {e}"),
        }
    }

    pub(crate) fn aparencia(&self, sistema: Aparencia) -> Aparencia {
        match self.tema {
            EscolhaTema::Sistema => sistema,
            EscolhaTema::Claro => Aparencia::Claro,
            EscolhaTema::Escuro => Aparencia::Escuro,
        }
    }

    /// Guarda o emoji no topo dos recentes (até 32).
    pub(crate) fn usar_emoji(&mut self, e: &str) {
        self.emojis_recentes.retain(|x| x != e);
        self.emojis_recentes.insert(0, e.to_owned());
        self.emojis_recentes.truncate(32);
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn recentes_sem_repetir_e_limitados() {
        let mut c = Config::default();
        for i in 0..40 {
            c.usar_emoji(&i.to_string());
        }
        c.usar_emoji("5");
        assert_eq!(c.emojis_recentes.len(), 32);
        assert_eq!(c.emojis_recentes[0], "5");
        assert_eq!(c.emojis_recentes.iter().filter(|e| *e == "5").count(), 1);
    }

    #[test]
    fn tema_escolhido_vence_o_sistema() {
        let mut c = Config::default();
        assert_eq!(c.aparencia(Aparencia::Escuro), Aparencia::Escuro);
        c.tema = EscolhaTema::Claro;
        assert_eq!(c.aparencia(Aparencia::Escuro), Aparencia::Claro);
    }
}
