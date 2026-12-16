//! Ligações de voz e de vídeo na janela: a chamada da conta (evento `chamada`), o relógio do
//! painel da chamada, a linha da ligação na conversa e as falas da transcrição. Os textos são os
//! do WhatsApp Web.

use jiff::tz::TimeZone;

use zap_api::{ChamadaUI, EstadoChamada, ItemTranscricao};

use crate::datas;

/// Em que ponto está a chamada da conta.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Fase {
    /// Recebida, esperando atender.
    Tocando,
    /// Feita daqui, esperando o outro lado.
    Chamando,
    EmChamada,
}

/// A chamada em andamento na conta, como a janela mostra.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct ChamadaAtual {
    pub fase: Fase,
    pub id: String,
    /// A conversa direta com a outra ponta.
    pub com: String,
    /// Quando o áudio conectou, em segundos Unix; zero antes disso.
    pub conectada_em: i64,
    pub mudo: bool,
    /// Chamada de vídeo (desde a oferta, ou desde que um dos lados ligou a câmera).
    pub video: bool,
    /// A câmera desta conta está ligada.
    pub camera: bool,
    pub camera_do_outro: bool,
    /// O outro lado pediu para passar a vídeo.
    pub pedido_de_video: bool,
}

impl ChamadaAtual {
    /// A chamada do evento; `None` quando ela acabou (ou o estado é desconhecido).
    pub(crate) fn do_estado(estado: &EstadoChamada) -> Option<Self> {
        let fase = match estado.estado.as_str() {
            "tocando" => Fase::Tocando,
            "chamando" => Fase::Chamando,
            "em_chamada" => Fase::EmChamada,
            _ => return None,
        };
        Some(Self {
            fase,
            id: estado.id.clone(),
            com: estado.com.clone(),
            conectada_em: estado.conectada_em,
            mudo: estado.mudo,
            video: estado.video,
            camera: estado.camera,
            camera_do_outro: estado.camera_do_outro,
            pedido_de_video: estado.pedido_de_video,
        })
    }

    /// O áudio conectou e o relógio da chamada corre.
    pub(crate) fn correndo(&self) -> bool {
        self.fase == Fase::EmChamada && self.conectada_em > 0
    }

    /// "Ligação de vídeo" ou "Ligação de voz".
    pub(crate) fn tipo(&self) -> &'static str {
        if self.video {
            "Ligação de vídeo"
        } else {
            "Ligação de voz"
        }
    }

    /// O que vai embaixo do nome: o tipo da ligação recebida, "Ligando...", "Conectando..." ou
    /// o relógio.
    pub(crate) fn situacao(&self, agora: i64) -> String {
        match self.fase {
            Fase::Tocando => self.tipo().to_owned(),
            Fase::Chamando => "Ligando...".to_owned(),
            Fase::EmChamada if self.correndo() => relogio(agora - self.conectada_em),
            Fase::EmChamada => "Conectando...".to_owned(),
        }
    }

    /// A câmera desta conta fica aberta na janela: ligada na chamada ou, na ligação de vídeo que
    /// toca, a prévia antes de atender.
    pub(crate) fn camera_na_janela(&self) -> bool {
        self.camera || (self.video && self.fase == Fase::Tocando)
    }
}

/// O relógio da chamada: "0:04", "2:14", e "1:02:03" a partir de uma hora.
pub(crate) fn relogio(segundos: i64) -> String {
    let s = segundos.max(0);
    let (h, m, s) = (s / 3600, s / 60 % 60, s % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m}:{s:02}")
    }
}

/// A duração da linha na conversa: "34 segundos", "1 minuto", "1 hora e 5 minutos".
pub(crate) fn duracao(segundos: i64) -> String {
    let plural = |n: i64, um: &str, varios: &str| {
        if n == 1 {
            format!("1 {um}")
        } else {
            format!("{n} {varios}")
        }
    };
    let s = segundos.max(0);
    let (h, m) = (s / 3600, s / 60 % 60);
    match (h, m) {
        (0, 0) => plural(s, "segundo", "segundos"),
        (0, m) => plural(m, "minuto", "minutos"),
        (h, 0) => plural(h, "hora", "horas"),
        (h, m) => format!(
            "{} e {}",
            plural(h, "hora", "horas"),
            plural(m, "minuto", "minutos")
        ),
    }
}

/// A cor do ícone da linha.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum CorLigacao {
    /// Atendida.
    Verde,
    /// Perdida (o texto também fica vermelho).
    Vermelho,
    /// Recusada.
    Cinza,
}

/// A linha de uma ligação na conversa, como o balão do WhatsApp Web: o tipo em cima e o
/// desfecho embaixo.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LinhaChamada {
    pub titulo: String,
    /// A duração da atendida ou o desfecho das outras.
    pub detalhe: String,
    /// Cor do ícone e do título: vermelho na perdida.
    pub cor: CorLigacao,
    pub video: bool,
    /// Mostra "Ver transcrição".
    pub transcricao: bool,
}

/// A linha da ligação `chamada`, feita (`de_mim`) ou recebida; na conta de agente, o título leva
/// "· agente".
pub(crate) fn linha(chamada: &ChamadaUI, de_mim: bool, agente: bool) -> LinhaChamada {
    let tipo = if chamada.video {
        "Ligação de vídeo"
    } else {
        "Ligação de voz"
    };
    let (titulo, detalhe, cor) = match chamada.situacao.as_str() {
        "atendida" if agente => (
            format!("{tipo} · agente"),
            duracao(chamada.duracao),
            CorLigacao::Verde,
        ),
        "atendida" => (tipo.to_owned(), duracao(chamada.duracao), CorLigacao::Verde),
        "perdida" if de_mim => (
            tipo.to_owned(),
            "Não atendida".to_owned(),
            CorLigacao::Verde,
        ),
        "perdida" => (
            format!("{tipo} perdida"),
            "Clique para retornar a ligação".to_owned(),
            CorLigacao::Vermelho,
        ),
        _ => (tipo.to_owned(), "Recusada".to_owned(), CorLigacao::Cinza),
    };
    LinhaChamada {
        titulo,
        detalhe,
        cor,
        video: chamada.video,
        transcricao: chamada.transcricao,
    }
}

/// Uma fala da transcrição, pronta para a tela.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Fala {
    /// Quem falou: o nome da pessoa ou "Agente".
    pub quem: String,
    pub agente: bool,
    /// A hora da fala ("18:20"), contada do início da chamada.
    pub hora: String,
    pub texto: String,
}

/// As falas da transcrição de uma chamada que começou em `inicio` (segundos Unix), com `pessoa`
/// no lugar de quem falou com o agente.
pub(crate) fn falas(
    itens: &[ItemTranscricao],
    inicio: i64,
    pessoa: &str,
    fuso: &TimeZone,
) -> Vec<Fala> {
    itens
        .iter()
        .map(|item| {
            let agente = item.quem == "agente";
            Fala {
                quem: if agente { "Agente" } else { pessoa }.to_owned(),
                agente,
                hora: datas::hora(inicio + item.em_ms / 1000, fuso),
                texto: item.texto.clone(),
            }
        })
        .collect()
}

#[cfg(test)]
mod tests {
    use super::*;

    fn estado(estado: &str, conectada_em: i64) -> EstadoChamada {
        EstadoChamada {
            estado: estado.to_owned(),
            id: "C1".to_owned(),
            com: "5511900000001@s.whatsapp.net".to_owned(),
            de_mim: false,
            conectada_em,
            mudo: false,
            ..EstadoChamada::default()
        }
    }

    fn chamada(situacao: &str, duracao: i64, transcricao: bool) -> ChamadaUI {
        ChamadaUI {
            situacao: situacao.to_owned(),
            duracao,
            transcricao,
            video: false,
        }
    }

    #[test]
    fn tela_chamada_estado_do_evento() {
        let tocando = ChamadaAtual::do_estado(&estado("tocando", 0)).expect("tocando");
        assert_eq!((tocando.fase, tocando.id.as_str()), (Fase::Tocando, "C1"));
        assert_eq!(
            ChamadaAtual::do_estado(&estado("chamando", 0)).map(|c| c.fase),
            Some(Fase::Chamando)
        );
        assert_eq!(
            ChamadaAtual::do_estado(&estado("em_chamada", 1000)).map(|c| c.conectada_em),
            Some(1000)
        );
        assert_eq!(ChamadaAtual::do_estado(&estado("encerrada", 1000)), None);
        assert_eq!(ChamadaAtual::do_estado(&estado("", 0)), None);
    }

    #[test]
    fn tela_chamada_situacao_embaixo_do_nome() {
        let situacao = |e: &str, conectada_em: i64, agora: i64| {
            ChamadaAtual::do_estado(&estado(e, conectada_em))
                .expect("chamada")
                .situacao(agora)
        };
        assert_eq!(situacao("tocando", 0, 50), "Ligação de voz");
        assert_eq!(situacao("chamando", 0, 50), "Ligando...");
        assert_eq!(situacao("em_chamada", 0, 50), "Conectando...");
        assert_eq!(situacao("em_chamada", 1000, 1004), "0:04");
        let video = ChamadaAtual::do_estado(&EstadoChamada {
            video: true,
            ..estado("tocando", 0)
        })
        .expect("chamada");
        assert_eq!(video.situacao(50), "Ligação de vídeo");
    }

    #[test]
    fn tela_chamada_camera_na_janela() {
        let chamada = |e: &str, video: bool, camera: bool| {
            ChamadaAtual::do_estado(&EstadoChamada {
                video,
                camera,
                ..estado(e, 0)
            })
            .expect("chamada")
            .camera_na_janela()
        };
        assert!(chamada("tocando", true, false), "a prévia antes de atender");
        assert!(
            !chamada("tocando", false, false),
            "a de voz não abre a câmera"
        );
        assert!(!chamada("em_chamada", true, false), "atendida sem câmera");
        assert!(chamada("em_chamada", true, true));
        assert!(chamada("chamando", true, true));
    }

    #[test]
    fn tela_chamada_relogio_e_duracao() {
        assert_eq!(relogio(0), "0:00");
        assert_eq!(relogio(134), "2:14");
        assert_eq!(relogio(3723), "1:02:03");
        assert_eq!(
            relogio(-5),
            "0:00",
            "relógio do computador atrás do serviço"
        );
        assert_eq!(duracao(34), "34 segundos");
        assert_eq!(duracao(1), "1 segundo");
        assert_eq!(duracao(60), "1 minuto");
        assert_eq!(duracao(199), "3 minutos");
        assert_eq!(duracao(3900), "1 hora e 5 minutos");
        assert_eq!(duracao(7200), "2 horas");
    }

    #[test]
    fn tela_chamada_linha_na_conversa() {
        let resumo = |c: ChamadaUI, de_mim: bool, agente: bool| {
            let l = linha(&c, de_mim, agente);
            (l.titulo, l.detalhe, l.cor)
        };
        let texto = |t: &str, d: &str, c: CorLigacao| (t.to_owned(), d.to_owned(), c);
        assert_eq!(
            resumo(chamada("atendida", 34, false), false, false),
            texto("Ligação de voz", "34 segundos", CorLigacao::Verde)
        );
        assert_eq!(
            resumo(chamada("perdida", 0, false), true, false),
            texto("Ligação de voz", "Não atendida", CorLigacao::Verde)
        );
        assert_eq!(
            resumo(chamada("perdida", 0, false), false, false),
            texto(
                "Ligação de voz perdida",
                "Clique para retornar a ligação",
                CorLigacao::Vermelho
            )
        );
        assert_eq!(
            resumo(chamada("recusada", 0, false), true, false),
            texto("Ligação de voz", "Recusada", CorLigacao::Cinza)
        );
        let agente = linha(&chamada("atendida", 240, true), true, true);
        assert_eq!(
            (
                agente.titulo.as_str(),
                agente.detalhe.as_str(),
                agente.transcricao
            ),
            ("Ligação de voz · agente", "4 minutos", true)
        );
        let video = linha(
            &ChamadaUI {
                video: true,
                ..chamada("perdida", 0, false)
            },
            true,
            false,
        );
        assert_eq!(
            (video.titulo.as_str(), video.video),
            ("Ligação de vídeo", true)
        );
    }

    #[test]
    fn tela_chamada_falas_da_transcricao() {
        let fuso = TimeZone::get("America/Sao_Paulo").expect("fuso");
        // 2026-12-15 21:20:00 UTC = 18:20 em São Paulo.
        let inicio = 1_797_369_600;
        let item = |quem: &str, texto: &str, em_ms: i64| ItemTranscricao {
            quem: quem.to_owned(),
            texto: texto.to_owned(),
            em_ms,
        };

        let falas = falas(
            &[
                item("pessoa", "Oi, me lembra o que ficou pendente?", 0),
                item("agente", "Ficou a enquete de sábado.", 61_000),
            ],
            inicio,
            "Maria Souza",
            &fuso,
        );

        assert_eq!(
            falas,
            [
                Fala {
                    quem: "Maria Souza".to_owned(),
                    agente: false,
                    hora: "18:20".to_owned(),
                    texto: "Oi, me lembra o que ficou pendente?".to_owned(),
                },
                Fala {
                    quem: "Agente".to_owned(),
                    agente: true,
                    hora: "18:21".to_owned(),
                    texto: "Ficou a enquete de sábado.".to_owned(),
                },
            ]
        );
    }
}
