//! Ligações de voz na janela: a chamada da conta (evento `chamada`), o relógio da tela de chamada,
//! a linha da ligação na conversa e as falas da transcrição.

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
        })
    }

    /// O áudio conectou e o relógio da chamada corre.
    pub(crate) fn correndo(&self) -> bool {
        self.fase == Fase::EmChamada && self.conectada_em > 0
    }

    /// O que vai embaixo do nome: "Chamada de voz", "Chamando…", "Conectando…" ou o relógio.
    pub(crate) fn situacao(&self, agora: i64) -> String {
        match self.fase {
            Fase::Tocando => "Chamada de voz".to_owned(),
            Fase::Chamando => "Chamando…".to_owned(),
            Fase::EmChamada if self.correndo() => relogio(agora - self.conectada_em),
            Fase::EmChamada => "Conectando…".to_owned(),
        }
    }
}

/// O relógio da chamada: "02:14", e "1:02:03" a partir de uma hora.
pub(crate) fn relogio(segundos: i64) -> String {
    let s = segundos.max(0);
    let (h, m, s) = (s / 3600, s / 60 % 60, s % 60);
    if h > 0 {
        format!("{h}:{m:02}:{s:02}")
    } else {
        format!("{m:02}:{s:02}")
    }
}

/// A duração da linha na conversa: "45 s", "3 min", "1 h 5 min".
pub(crate) fn duracao(segundos: i64) -> String {
    let s = segundos.max(0);
    let (h, m) = (s / 3600, s / 60 % 60);
    match (h, m) {
        (0, 0) => format!("{s} s"),
        (0, m) => format!("{m} min"),
        (h, 0) => format!("{h} h"),
        (h, m) => format!("{h} h {m} min"),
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

/// A linha de uma ligação na conversa.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct LinhaChamada {
    pub titulo: String,
    pub cor: CorLigacao,
    /// A duração da atendida; vazia nas outras.
    pub duracao: String,
    /// Mostra "Ver transcrição".
    pub transcricao: bool,
}

/// A linha da ligação `chamada`, feita (`de_mim`) ou recebida; na conta de agente, o título leva
/// "· agente".
pub(crate) fn linha(chamada: &ChamadaUI, de_mim: bool, agente: bool) -> LinhaChamada {
    let (titulo, cor) = match chamada.situacao.as_str() {
        "atendida" if agente => ("Chamada de voz · agente", CorLigacao::Verde),
        "atendida" => ("Chamada de voz", CorLigacao::Verde),
        "perdida" if de_mim => ("Chamada de voz não atendida", CorLigacao::Vermelho),
        "perdida" => ("Chamada de voz perdida", CorLigacao::Vermelho),
        _ => ("Chamada recusada", CorLigacao::Cinza),
    };
    LinhaChamada {
        titulo: titulo.to_owned(),
        cor,
        duracao: if cor == CorLigacao::Verde {
            duracao(chamada.duracao)
        } else {
            String::new()
        },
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
        }
    }

    fn chamada(situacao: &str, duracao: i64, transcricao: bool) -> ChamadaUI {
        ChamadaUI {
            situacao: situacao.to_owned(),
            duracao,
            transcricao,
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
        assert_eq!(situacao("tocando", 0, 50), "Chamada de voz");
        assert_eq!(situacao("chamando", 0, 50), "Chamando…");
        assert_eq!(situacao("em_chamada", 0, 50), "Conectando…");
        assert_eq!(situacao("em_chamada", 1000, 1134), "02:14");
    }

    #[test]
    fn tela_chamada_relogio_e_duracao() {
        assert_eq!(relogio(0), "00:00");
        assert_eq!(relogio(134), "02:14");
        assert_eq!(relogio(3723), "1:02:03");
        assert_eq!(
            relogio(-5),
            "00:00",
            "relógio do computador atrás do serviço"
        );
        assert_eq!(duracao(45), "45 s");
        assert_eq!(duracao(180), "3 min");
        assert_eq!(duracao(199), "3 min");
        assert_eq!(duracao(3900), "1 h 5 min");
        assert_eq!(duracao(7200), "2 h");
    }

    #[test]
    fn tela_chamada_linha_na_conversa() {
        assert_eq!(
            linha(&chamada("atendida", 180, false), false, false),
            LinhaChamada {
                titulo: "Chamada de voz".to_owned(),
                cor: CorLigacao::Verde,
                duracao: "3 min".to_owned(),
                transcricao: false,
            }
        );
        let perdida = linha(&chamada("perdida", 0, false), false, false);
        assert_eq!(
            (
                perdida.titulo.as_str(),
                perdida.cor,
                perdida.duracao.as_str()
            ),
            ("Chamada de voz perdida", CorLigacao::Vermelho, "")
        );
        let sem_resposta = linha(&chamada("perdida", 0, false), true, false);
        assert_eq!(
            (sem_resposta.titulo.as_str(), sem_resposta.cor),
            ("Chamada de voz não atendida", CorLigacao::Vermelho)
        );
        let recusada = linha(&chamada("recusada", 0, false), true, false);
        assert_eq!(
            (recusada.titulo.as_str(), recusada.cor),
            ("Chamada recusada", CorLigacao::Cinza)
        );
        let agente = linha(&chamada("atendida", 240, true), true, true);
        assert_eq!(
            (
                agente.titulo.as_str(),
                agente.duracao.as_str(),
                agente.transcricao
            ),
            ("Chamada de voz · agente", "4 min", true)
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
