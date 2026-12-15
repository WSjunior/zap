//! Download de mídia no balão: os estados que o balão mostra enquanto a mídia chega, com os
//! textos do mock aprovado. O arquivo continua indo direto para Downloads.

/// Estado do download de uma mídia (por mensagem).
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Baixa {
    Baixando,
    /// A rota deu 410: a mídia venceu no servidor do WhatsApp; o clique pede ao celular.
    Indisponivel,
    /// `?reenviar=1` em andamento.
    Pedindo,
    /// O celular também não tem a mídia: sem clique.
    Perdida,
    /// Falha de rede ou do servidor, com o motivo; o clique tenta de novo.
    Falhou(String),
    /// Cancelada no X do anel; o clique baixa de novo.
    Cancelada,
    /// O documento foi salvo em Downloads.
    Salvo,
}

/// O que aparece sobre a foto ou o vídeo enquanto o arquivo não está aqui.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Controle {
    /// Seta de baixar com o tamanho do arquivo.
    Baixar,
    /// Anel girando com o X no meio.
    Cancelar,
}

impl Baixa {
    /// Estado depois de um erro da rota (`codigo` é o status HTTP, quando houve).
    pub(crate) fn apos_erro(&self, codigo: Option<u16>, motivo: &str) -> Baixa {
        match (self, codigo) {
            (Baixa::Pedindo, Some(410)) => Baixa::Perdida,
            (_, Some(410)) => Baixa::Indisponivel,
            _ => Baixa::Falhou(motivo.to_owned()),
        }
    }

    /// O que aparece sobre a foto ou o vídeo. A perdida não mostra nada: o clique abre o aviso.
    pub(crate) fn controle(&self) -> Option<Controle> {
        match self {
            Baixa::Baixando | Baixa::Pedindo => Some(Controle::Cancelar),
            Baixa::Indisponivel | Baixa::Cancelada | Baixa::Falhou(_) => Some(Controle::Baixar),
            Baixa::Perdida | Baixa::Salvo => None,
        }
    }

    /// O estado depois de cancelar, quando há o que cancelar.
    pub(crate) fn cancelada(&self) -> Option<Baixa> {
        match self {
            Baixa::Baixando => Some(Baixa::Cancelada),
            Baixa::Pedindo => Some(Baixa::Indisponivel),
            _ => None,
        }
    }

    /// O clique pede a mídia ao celular (`?reenviar=1`) em vez de baixar de novo.
    pub(crate) fn pede_ao_celular(&self) -> bool {
        *self == Baixa::Indisponivel
    }

    /// Mostra o anel girando no lugar do botão ou sobre a foto.
    pub(crate) fn girando(&self) -> bool {
        matches!(self, Baixa::Baixando | Baixa::Pedindo)
    }
}

/// Título e texto do aviso de mídia que nem o celular tem mais.
pub(crate) fn aviso_de_perdida(tipo: &str, gif: bool) -> (&'static str, &'static str) {
    match tipo {
        "video" if gif => (
            "GIF indisponível",
            "Não é possível abrir o GIF porque ele não está mais no seu celular.",
        ),
        "video" => (
            "Vídeo indisponível",
            "Não é possível reproduzir o vídeo porque ele não está mais no seu celular.",
        ),
        "audio" => (
            "Mensagem de voz indisponível",
            "Não é possível reproduzir a mensagem de voz porque ela não está mais no seu celular.",
        ),
        "documento" => (
            "Documento indisponível",
            "Não é possível baixar o documento porque ele não está mais no seu celular.",
        ),
        "figurinha" => (
            "Figurinha indisponível",
            "Não é possível baixar esta figurinha porque ela não está mais no seu celular.",
        ),
        _ => (
            "Imagem indisponível",
            "Não é possível abrir a imagem porque ela não está mais no seu celular.",
        ),
    }
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn vencida_pede_ao_celular_e_depois_desiste() {
        let primeiro = Baixa::Baixando.apos_erro(Some(410), "Mídia indisponível");
        assert_eq!(primeiro, Baixa::Indisponivel);
        assert!(primeiro.pede_ao_celular());
        let segundo = Baixa::Pedindo.apos_erro(Some(410), "Mídia indisponível");
        assert_eq!(segundo, Baixa::Perdida);
        assert!(!segundo.pede_ao_celular());
    }

    #[test]
    fn falha_do_servidor_guarda_o_motivo() {
        assert_eq!(
            Baixa::Baixando.apos_erro(Some(502), "não foi possível baixar a mídia"),
            Baixa::Falhou("não foi possível baixar a mídia".into())
        );
        assert_eq!(
            Baixa::Pedindo.apos_erro(None, "conexão recusada"),
            Baixa::Falhou("conexão recusada".into())
        );
    }

    #[test]
    fn controle_sobre_a_foto_por_estado() {
        assert_eq!(Baixa::Baixando.controle(), Some(Controle::Cancelar));
        assert_eq!(Baixa::Pedindo.controle(), Some(Controle::Cancelar));
        assert_eq!(Baixa::Indisponivel.controle(), Some(Controle::Baixar));
        assert_eq!(Baixa::Cancelada.controle(), Some(Controle::Baixar));
        assert_eq!(
            Baixa::Falhou("sem rede".into()).controle(),
            Some(Controle::Baixar)
        );
        // Perdida não mostra nada por cima: o clique abre o aviso.
        assert_eq!(Baixa::Perdida.controle(), None);
        assert_eq!(Baixa::Salvo.controle(), None);
    }

    #[test]
    fn cancelar_volta_para_o_botao_de_baixar() {
        assert_eq!(Baixa::Baixando.cancelada(), Some(Baixa::Cancelada));
        // O pedido ao celular cancelado volta a pedir no próximo clique.
        assert_eq!(Baixa::Pedindo.cancelada(), Some(Baixa::Indisponivel));
        assert_eq!(Baixa::Perdida.cancelada(), None);
    }
}
