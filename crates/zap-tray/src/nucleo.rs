//! O estado do tray e o que cada entrada dispara, sem D-Bus, socket nem relógio: o instante
//! chega como argumento, e os efeitos saem pelas [`Portas`].
//!
//! Entradas são os eventos do serviço, os itens do menu, os cliques nas notificações e as
//! respostas dos pedidos ao socket. O [`Visual`] é o que o ícone e o menu mostram, e o
//! [`Nucleo::prazo`] diz quando o laço precisa chamar o [`Nucleo::vencer`]: contagem pendente,
//! nova tentativa de abrir a conversa e fim da pausa.

use std::collections::{HashSet, VecDeque};

use jiff::tz::TimeZone;
use jiff::{SignedDuration, Timestamp};

use zap_api::{EstadoChamada, Evento, MensagemUI, ResumoConversa};
use zap_historico::ErroHistorico;
use zap_regras::tray::{EstadoTray, deve_notificar, texto_notificacao, total_nao_lidas};

use crate::avisos::{
    ACAO_ATENDER, ACAO_LIDA, ACAO_RECUSAR, Acao, Aviso, CORPO_CHAMADA, CORPO_CHAMADA_VIDEO,
};
use crate::icones::Icone;

/// Intervalo mínimo entre duas leituras do histórico para o contador.
pub(crate) const INTERVALO_CONTAGEM: SignedDuration = SignedDuration::from_millis(500);
/// A pausa curta do menu.
pub(crate) const PAUSA_CURTA: SignedDuration = SignedDuration::from_hours(1);
/// Quantas mensagens já tratadas o tray lembra (a mesma mensagem volta em edições e reações).
const LIMITE_VISTAS: usize = 2000;
/// Tentativas de pedir à janela que abra a conversa do clique na notificação.
const TENTATIVAS_ABRIR: u32 = 10;
/// Pausa entre as tentativas: a janela pode estar abrindo.
const INTERVALO_ABRIR: SignedDuration = SignedDuration::from_millis(700);

/// Texto do item de pausa sem pausa.
pub(crate) const PAUSAR_UMA_HORA: &str = "Pausar notificações por 1 hora";
/// Texto do item de pausa durante a pausa.
pub(crate) const RETOMAR: &str = "Retomar notificações";

/// Item do menu da bandeja (ou o clique no ícone, que é o [`ItemMenu::Abrir`]).
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum ItemMenu {
    Abrir,
    Pausar,
    PausarAteAmanha,
    Anonimo,
    Sair,
}

/// O que chega ao laço do tray.
#[derive(Debug)]
pub(crate) enum Entrada {
    /// O fluxo de eventos abriu.
    Conectado,
    /// O fluxo de eventos não abriu ou caiu.
    Desconectado,
    Evento(Evento),
    Menu(ItemMenu),
    /// Clique numa notificação.
    Acao(Acao),
    /// O modo anônimo lido do serviço (resposta do [`Pedido::LerAnonimo`]).
    Anonimo(bool),
    /// Resposta de um [`Pedido::Abrir`].
    Aberta {
        conversa: String,
        tentativa: u32,
        ok: bool,
    },
}

/// Chamada ao socket, feita fora do laço; as respostas que importam voltam como [`Entrada`].
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) enum Pedido {
    /// `GET /anonimo`, ao conectar: o evento só avisa as trocas.
    LerAnonimo,
    /// `POST /anonimo`; o menu muda quando o evento `anonimo` volta.
    DefinirAnonimo(bool),
    /// `POST /lida`.
    Lida(String),
    /// `POST /abrir`.
    Abrir { conversa: String, tentativa: u32 },
    /// `POST /chamadas/atender` com o ID da chamada.
    Atender(String),
    /// `POST /chamadas/recusar` com o ID da chamada.
    Recusar(String),
}

/// O que o ícone e o menu mostram.
#[derive(Debug, Clone, PartialEq, Eq)]
pub(crate) struct Visual {
    pub(crate) icone: Icone,
    /// Dica do ícone.
    pub(crate) dica: String,
    /// O item de informação do menu (desabilitado).
    pub(crate) info: String,
    /// O item de pausa: [`PAUSAR_UMA_HORA`] ou [`RETOMAR`].
    pub(crate) pausar: &'static str,
    /// "Pausar até amanhã" some durante a pausa.
    pub(crate) pausar_amanha: bool,
    /// Modo anônimo do `serve` (nada é marcado como lido).
    pub(crate) anonimo_marcado: bool,
    /// O modo anônimo só se troca depois que o serviço disse qual é.
    pub(crate) anonimo_habilitado: bool,
}

/// Se o laço continua depois da entrada.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum Fluxo {
    Continuar,
    /// "Sair do ícone".
    Sair,
}

/// Os efeitos do núcleo; o laço liga cada um ao histórico, ao D-Bus, ao socket e à janela.
pub(crate) trait Portas {
    /// Conversas da lista principal, do histórico em modo leitura.
    fn conversas(&mut self) -> Result<Vec<ResumoConversa>, ErroHistorico>;
    /// O resumo de uma conversa, do histórico em modo leitura.
    fn resumo(&mut self, jid: &str) -> Result<ResumoConversa, ErroHistorico>;
    fn notificar(&mut self, aviso: Aviso);
    /// Tira a notificação da conversa (foi lida em outro lugar).
    fn fechar_aviso(&mut self, conversa: &str);
    /// Tira a notificação da chamada (parou de tocar).
    fn fechar_chamada(&mut self, id: &str);
    fn pedir(&mut self, pedido: Pedido);
    fn mostrar_janela(&mut self, agora: Timestamp);
    /// Passa ao ícone e ao menu o visual que mudou.
    fn desenhar(&mut self, visual: &Visual);
}

/// O estado do tray.
#[derive(Debug)]
pub(crate) struct Nucleo {
    fuso: TimeZone,
    estado: EstadoTray,
    visual: Visual,
    conectado: bool,
    /// O servidor de notificações respondeu na partida.
    com_avisos: bool,
    vistas: Vistas,
    /// Quando a contagem pedida vence.
    contagem: Option<Timestamp>,
    abertura: Option<Abertura>,
    /// A chamada que toca com a notificação aberta.
    tocando: Option<String>,
}

/// O pedido de abrir a conversa em andamento.
#[derive(Debug)]
struct Abertura {
    conversa: String,
    tentativa: u32,
    /// Quando sai a próxima tentativa; `None` enquanto a anterior não respondeu.
    proxima: Option<Timestamp>,
}

impl Nucleo {
    /// `fuso` é o do "Pausar até amanhã".
    pub(crate) fn new(com_avisos: bool, fuso: TimeZone) -> Self {
        Self {
            fuso,
            estado: EstadoTray::default(),
            visual: Visual {
                icone: Icone::Cinza,
                dica: "zap: conectando...".to_owned(),
                info: "Conectando ao zap serve...".to_owned(),
                pausar: PAUSAR_UMA_HORA,
                pausar_amanha: true,
                anonimo_marcado: false,
                anonimo_habilitado: false,
            },
            conectado: false,
            com_avisos,
            vistas: Vistas::default(),
            contagem: None,
            abertura: None,
            tocando: None,
        }
    }

    pub(crate) fn visual(&self) -> &Visual {
        &self.visual
    }

    /// Trata uma entrada.
    pub(crate) fn tratar(
        &mut self,
        entrada: Entrada,
        agora: Timestamp,
        portas: &mut impl Portas,
    ) -> Fluxo {
        match entrada {
            Entrada::Conectado => {
                self.conectado = true;
                self.pedir_contagem(agora);
                portas.pedir(Pedido::LerAnonimo);
            }
            Entrada::Desconectado => self.desconectar(portas),
            Entrada::Evento(evento) => self.evento(evento, agora, portas),
            Entrada::Menu(ItemMenu::Sair) => return Fluxo::Sair,
            Entrada::Menu(item) => self.menu(item, agora, portas),
            Entrada::Acao(acao) => self.acao(acao, agora, portas),
            Entrada::Anonimo(ligado) => self.definir_anonimo(ligado, agora),
            Entrada::Aberta {
                conversa,
                tentativa,
                ok,
            } => self.aberta(&conversa, tentativa, ok, agora),
        }
        Fluxo::Continuar
    }

    /// O próximo instante em que o laço precisa chamar o [`Nucleo::vencer`].
    pub(crate) fn prazo(&self) -> Option<Timestamp> {
        let abrir = self.abertura.as_ref().and_then(|a| a.proxima);
        [self.contagem, abrir, self.estado.pausado_ate]
            .into_iter()
            .flatten()
            .min()
    }

    /// Faz o que venceu até `agora`: a contagem, a próxima tentativa de abrir a conversa e o
    /// fim da pausa.
    pub(crate) fn vencer(&mut self, agora: Timestamp, portas: &mut impl Portas) {
        if self.contagem.is_some_and(|prazo| prazo <= agora) {
            self.contagem = None;
            self.contar(agora, portas);
        }
        if let Some(abertura) = &mut self.abertura
            && abertura.proxima.is_some_and(|prazo| prazo <= agora)
        {
            abertura.proxima = None;
            portas.pedir(Pedido::Abrir {
                conversa: abertura.conversa.clone(),
                tentativa: abertura.tentativa,
            });
        }
        if self.estado.pausado_ate.is_some_and(|ate| ate <= agora) {
            self.estado.pausado_ate = None;
            self.mostrar_pausa(false);
        }
    }

    fn evento(&mut self, evento: Evento, agora: Timestamp, portas: &mut impl Portas) {
        match evento {
            Evento::Conversa(_) | Evento::Recibo(_) => self.pedir_contagem(agora),
            Evento::Anonimo(modo) => self.definir_anonimo(modo.ligado, agora),
            Evento::Foco(foco) => {
                self.estado.conversa_em_foco = foco.conversa;
                self.estado.janela_focada = foco.focada;
            }
            Evento::Mensagem(mensagem) => {
                let chave = format!("{}/{}", mensagem.conversa, mensagem.id);
                if !mensagem.id.is_empty() && !self.vistas.ja_vista(chave) {
                    self.notificar(&mensagem, agora, portas);
                }
            }
            Evento::Presenca(_)
            | Evento::Recarregar
            | Evento::Antigas(_)
            | Evento::Automacao
            | Evento::Politica
            | Evento::Abrir(_)
            | Evento::Pareamento(_) => {}
            Evento::Chamada(chamada) => self.chamada(&chamada, agora, portas),
        }
    }

    /// A chamada recebida que começa a tocar ganha a notificação residente; ela sai quando a
    /// chamada para de tocar (atendida, recusada, perdida ou atendida em outro aparelho).
    fn chamada(&mut self, chamada: &EstadoChamada, agora: Timestamp, portas: &mut impl Portas) {
        let toca = chamada.estado == "tocando" && !chamada.de_mim;
        if toca && self.tocando.as_deref() == Some(chamada.id.as_str()) {
            return;
        }
        self.parar_de_tocar(portas);
        if !toca || !self.com_avisos || self.estado.pausado(agora) {
            return;
        }
        // Sem a conversa, o telefone; o `@lid` não é telefone e não aparece.
        let titulo = portas.resumo(&chamada.com).map_or_else(
            |_| match chamada.com.split_once('@') {
                Some((numero, "s.whatsapp.net")) => format!("+{numero}"),
                _ => "Sem nome".to_owned(),
            },
            |resumo| resumo.nome,
        );
        portas.notificar(Aviso {
            conversa: chamada.com.clone(),
            titulo,
            corpo: if chamada.video {
                CORPO_CHAMADA_VIDEO
            } else {
                CORPO_CHAMADA
            }
            .to_owned(),
            com_lida: false,
            chamada: Some(chamada.id.clone()),
        });
        self.tocando = Some(chamada.id.clone());
    }

    /// Fecha a notificação da chamada que tocava.
    fn parar_de_tocar(&mut self, portas: &mut impl Portas) {
        if let Some(id) = self.tocando.take() {
            portas.fechar_chamada(&id);
        }
    }

    fn menu(&mut self, item: ItemMenu, agora: Timestamp, portas: &mut impl Portas) {
        match item {
            ItemMenu::Abrir => portas.mostrar_janela(agora),
            ItemMenu::Pausar => self.pausar(agora + PAUSA_CURTA, agora),
            ItemMenu::PausarAteAmanha => self.pausar(amanha(agora, &self.fuso), agora),
            ItemMenu::Anonimo => portas.pedir(Pedido::DefinirAnonimo(!self.visual.anonimo_marcado)),
            // Tratado em `tratar`, que encerra o laço.
            ItemMenu::Sair => {}
        }
    }

    fn acao(&mut self, acao: Acao, agora: Timestamp, portas: &mut impl Portas) {
        match (acao.chave.as_str(), &acao.chamada) {
            (ACAO_LIDA, None) => return portas.pedir(Pedido::Lida(acao.conversa)),
            (ACAO_RECUSAR, Some(id)) => return portas.pedir(Pedido::Recusar(id.clone())),
            // Atende e abre a janela na conversa, onde ficam o mudo e o desligar.
            (ACAO_ATENDER, Some(id)) => portas.pedir(Pedido::Atender(id.clone())),
            _ => {}
        }
        portas.mostrar_janela(agora);
        portas.pedir(Pedido::Abrir {
            conversa: acao.conversa.clone(),
            tentativa: 0,
        });
        self.abertura = Some(Abertura {
            conversa: acao.conversa,
            tentativa: 0,
            proxima: None,
        });
    }

    /// Resposta de uma tentativa de abrir: insiste até a quarta mesmo com a janela respondendo
    /// (ela pode estar abrindo e perder o pedido) e desiste na décima.
    fn aberta(&mut self, conversa: &str, tentativa: u32, ok: bool, agora: Timestamp) {
        let Some(abertura) = &mut self.abertura else {
            return;
        };
        if abertura.conversa != conversa || abertura.tentativa != tentativa {
            // Resposta de um clique anterior, já substituído.
        } else if (ok && tentativa > 2) || tentativa + 1 >= TENTATIVAS_ABRIR {
            self.abertura = None;
        } else {
            abertura.tentativa = tentativa + 1;
            abertura.proxima = Some(agora + INTERVALO_ABRIR);
        }
    }

    /// Liga a pausa; se já estiver pausado, o mesmo item retoma.
    fn pausar(&mut self, ate: Timestamp, agora: Timestamp) {
        let pausado = self.estado.pausado(agora);
        self.estado.pausado_ate = if pausado { None } else { Some(ate) };
        self.mostrar_pausa(!pausado);
    }

    fn mostrar_pausa(&mut self, pausado: bool) {
        self.visual.pausar = if pausado { RETOMAR } else { PAUSAR_UMA_HORA };
        self.visual.pausar_amanha = !pausado;
    }

    fn definir_anonimo(&mut self, ligado: bool, agora: Timestamp) {
        self.visual.anonimo_marcado = ligado;
        self.visual.anonimo_habilitado = true;
        // A dica mostra o modo.
        self.pedir_contagem(agora);
    }

    fn desconectar(&mut self, portas: &mut impl Portas) {
        // Sem o serviço, a chamada que tocava caiu junto.
        self.parar_de_tocar(portas);
        self.conectado = false;
        self.visual.icone = Icone::Cinza;
        self.visual.dica = "zap: sem conexão com o zap serve".to_owned();
        self.visual.info = "Sem conexão com o zap serve".to_owned();
        self.visual.anonimo_habilitado = false;
    }

    /// Agenda a contagem para daqui a [`INTERVALO_CONTAGEM`]; pedidos nesse meio-tempo entram
    /// na mesma leitura.
    fn pedir_contagem(&mut self, agora: Timestamp) {
        if self.contagem.is_none() {
            self.contagem = Some(agora + INTERVALO_CONTAGEM);
        }
    }

    /// Atualiza o contador pelo histórico e tira a notificação das conversas lidas em outro
    /// lugar.
    fn contar(&mut self, agora: Timestamp, portas: &mut impl Portas) {
        let conversas = match portas.conversas() {
            Ok(conversas) => conversas,
            Err(erro) => {
                log::warn!("não foi possível contar as não lidas: {erro}");
                return;
            }
        };
        if !self.conectado {
            return;
        }
        let (mensagens, com_nao_lidas) = total_nao_lidas(&conversas, agora);
        self.visual.icone = Icone::Contador(mensagens);
        let mut dica = if mensagens > 0 {
            format!("zap: {mensagens} não lidas")
        } else {
            "zap".to_owned()
        };
        if self.visual.anonimo_marcado {
            dica.push_str(" (modo anônimo)");
        }
        self.visual.dica = dica;
        self.visual.info = info_nao_lidas(mensagens, com_nao_lidas);
        if self.com_avisos {
            for c in conversas
                .iter()
                .filter(|c| c.nao_lidas == 0 && !c.marcada_nao_lida)
            {
                portas.fechar_aviso(&c.jid);
            }
        }
    }

    fn notificar(&mut self, mensagem: &MensagemUI, agora: Timestamp, portas: &mut impl Portas) {
        if !self.com_avisos || mensagem.de_mim || mensagem.apagada {
            return;
        }
        let resumo = match portas.resumo(&mensagem.conversa) {
            Ok(resumo) => resumo,
            Err(erro) => {
                log::warn!(
                    "não foi possível ler a conversa {}: {erro}",
                    mensagem.conversa
                );
                return;
            }
        };
        if deve_notificar(&self.estado, &resumo, mensagem, agora) {
            let (titulo, corpo) = texto_notificacao(&resumo, mensagem);
            // No modo anônimo o serve recusa marcar como lida: a notificação nem oferece o botão.
            portas.notificar(Aviso {
                conversa: mensagem.conversa.clone(),
                titulo,
                corpo,
                com_lida: !self.visual.anonimo_marcado,
                chamada: None,
            });
        }
    }
}

/// As mensagens já tratadas, até [`LIMITE_VISTAS`], esquecendo as mais antigas.
#[derive(Debug, Default)]
struct Vistas {
    conjunto: HashSet<String>,
    ordem: VecDeque<String>,
}

impl Vistas {
    /// Marca a mensagem; diz se ela já tinha sido vista.
    fn ja_vista(&mut self, chave: String) -> bool {
        if self.conjunto.contains(&chave) {
            return true;
        }
        self.conjunto.insert(chave.clone());
        self.ordem.push_back(chave);
        if self.ordem.len() > LIMITE_VISTAS
            && let Some(antiga) = self.ordem.pop_front()
        {
            self.conjunto.remove(&antiga);
        }
        false
    }
}

/// Amanhã às 8h, no `fuso`.
fn amanha(agora: Timestamp, fuso: &TimeZone) -> Timestamp {
    let hoje = agora.to_zoned_datetime(fuso.clone()).date();
    hoje.tomorrow()
        .and_then(|dia| dia.at(8, 0, 0, 0).to_zoned_datetime(fuso.clone()))
        .map_or(agora + SignedDuration::from_hours(24), |z| z.timestamp())
}

/// O texto do item de informação.
fn info_nao_lidas(mensagens: i64, conversas: i64) -> String {
    match (mensagens, conversas) {
        (0, _) => "Nenhuma mensagem não lida".to_owned(),
        (_, 1) => format!("{mensagens} não lidas em 1 conversa"),
        _ => format!("{mensagens} não lidas em {conversas} conversas"),
    }
}

#[cfg(test)]
mod tests {
    use std::collections::HashMap;

    use zap_api::{EstadoChamada, EventoRecibo, Foco, ModoAnonimo, SoJid};

    use super::*;

    fn fuso() -> TimeZone {
        TimeZone::fixed(jiff::tz::offset(-3))
    }

    #[derive(Default)]
    struct PortasFalsas {
        conversas: Vec<ResumoConversa>,
        falha_leitura: bool,
        resumos: HashMap<String, ResumoConversa>,
        leituras: usize,
        resumos_lidos: usize,
        avisos: Vec<Aviso>,
        fechados: Vec<String>,
        chamadas_fechadas: Vec<String>,
        pedidos: Vec<Pedido>,
        janelas: usize,
    }

    impl Portas for PortasFalsas {
        fn conversas(&mut self) -> Result<Vec<ResumoConversa>, ErroHistorico> {
            self.leituras += 1;
            if self.falha_leitura {
                return Err(ErroHistorico::NaoEncontrado);
            }
            Ok(self.conversas.clone())
        }

        fn resumo(&mut self, jid: &str) -> Result<ResumoConversa, ErroHistorico> {
            self.resumos_lidos += 1;
            self.resumos
                .get(jid)
                .cloned()
                .ok_or(ErroHistorico::NaoEncontrado)
        }

        fn notificar(&mut self, aviso: Aviso) {
            self.avisos.push(aviso);
        }

        fn fechar_aviso(&mut self, conversa: &str) {
            self.fechados.push(conversa.to_owned());
        }

        fn fechar_chamada(&mut self, id: &str) {
            self.chamadas_fechadas.push(id.to_owned());
        }

        fn pedir(&mut self, pedido: Pedido) {
            self.pedidos.push(pedido);
        }

        fn mostrar_janela(&mut self, _agora: Timestamp) {
            self.janelas += 1;
        }

        fn desenhar(&mut self, _visual: &Visual) {}
    }

    fn t0() -> Timestamp {
        "2026-12-13T15:00:00Z".parse().expect("instante")
    }

    fn ms(n: i64) -> SignedDuration {
        SignedDuration::from_millis(n)
    }

    fn conversa(jid: &str, nao_lidas: i64) -> ResumoConversa {
        ResumoConversa {
            jid: jid.to_owned(),
            nome: "Futebol".to_owned(),
            tipo: "grupo".to_owned(),
            nao_lidas,
            ..ResumoConversa::default()
        }
    }

    fn mensagem(id: &str, em: Timestamp) -> MensagemUI {
        MensagemUI {
            conversa: "g@g.us".to_owned(),
            id: id.to_owned(),
            autor: "Marcos".to_owned(),
            tipo: "texto".to_owned(),
            texto: "oi".to_owned(),
            em: em.as_second(),
            ..MensagemUI::default()
        }
    }

    fn evento_mensagem(m: MensagemUI) -> Entrada {
        Entrada::Evento(Evento::Mensagem(Box::new(m)))
    }

    /// Núcleo conectado, já com a primeira contagem feita.
    fn conectado(portas: &mut PortasFalsas) -> Nucleo {
        let mut nucleo = Nucleo::new(true, fuso());
        nucleo.tratar(Entrada::Conectado, t0(), portas);
        nucleo.vencer(t0() + INTERVALO_CONTAGEM, portas);
        portas.pedidos.clear();
        portas.leituras = 0;
        portas
            .resumos
            .insert("g@g.us".to_owned(), conversa("g@g.us", 1));
        nucleo
    }

    #[test]
    fn comeca_cinza_conectando() {
        assert_eq!(
            Nucleo::new(true, fuso()).visual(),
            &Visual {
                icone: Icone::Cinza,
                dica: "zap: conectando...".to_owned(),
                info: "Conectando ao zap serve...".to_owned(),
                pausar: "Pausar notificações por 1 hora",
                pausar_amanha: true,
                anonimo_marcado: false,
                anonimo_habilitado: false,
            }
        );
    }

    #[test]
    fn conectar_le_o_anonimo_e_conta_depois_de_500_ms() {
        let mut portas = PortasFalsas {
            conversas: vec![conversa("a@s.whatsapp.net", 3), conversa("b@g.us", 2)],
            ..PortasFalsas::default()
        };
        let mut nucleo = Nucleo::new(true, fuso());
        nucleo.tratar(Entrada::Conectado, t0(), &mut portas);
        assert_eq!(portas.pedidos, [Pedido::LerAnonimo]);
        assert_eq!(nucleo.prazo(), Some(t0() + ms(500)));
        nucleo.vencer(t0() + ms(499), &mut portas);
        assert_eq!(portas.leituras, 0, "antes de 500 ms não lê o histórico");
        nucleo.vencer(t0() + ms(500), &mut portas);
        assert_eq!(portas.leituras, 1);
        assert_eq!(nucleo.prazo(), None);
        let visual = nucleo.visual();
        assert_eq!(visual.icone, Icone::Contador(5));
        assert_eq!(visual.dica, "zap: 5 não lidas");
        assert_eq!(visual.info, "5 não lidas em 2 conversas");
    }

    #[test]
    fn contagem_com_uma_conversa_e_sem_nenhuma() {
        let mut portas = PortasFalsas {
            conversas: vec![conversa("a@s.whatsapp.net", 3), conversa("b@g.us", 0)],
            ..PortasFalsas::default()
        };
        let mut nucleo = conectado(&mut portas);
        assert_eq!(nucleo.visual().info, "3 não lidas em 1 conversa");
        portas.conversas = vec![conversa("b@g.us", 0)];
        let recibo = Entrada::Evento(Evento::Recibo(EventoRecibo::default()));
        nucleo.tratar(recibo, t0() + ms(1000), &mut portas);
        nucleo.vencer(t0() + ms(1500), &mut portas);
        let visual = nucleo.visual();
        assert_eq!(visual.icone, Icone::Contador(0));
        assert_eq!(visual.dica, "zap");
        assert_eq!(visual.info, "Nenhuma mensagem não lida");
    }

    #[test]
    fn eventos_em_rajada_leem_o_historico_uma_vez() {
        let mut portas = PortasFalsas::default();
        let mut nucleo = conectado(&mut portas);
        let inicio = t0() + ms(2000);
        for i in 0..20 {
            let evento = Evento::Conversa(SoJid {
                jid: "g@g.us".to_owned(),
            });
            nucleo.tratar(Entrada::Evento(evento), inicio + ms(i * 10), &mut portas);
            nucleo.vencer(inicio + ms(i * 10), &mut portas);
        }
        assert_eq!(nucleo.prazo(), Some(inicio + ms(500)));
        nucleo.vencer(inicio + ms(500), &mut portas);
        assert_eq!(portas.leituras, 1);
    }

    #[test]
    fn contagem_fecha_a_notificacao_da_conversa_lida_em_outro_lugar() {
        let mut lida = conversa("lida@s.whatsapp.net", 0);
        lida.nome = "Lida".to_owned();
        let mut marcada = conversa("marcada@s.whatsapp.net", 0);
        marcada.marcada_nao_lida = true;
        let mut portas = PortasFalsas {
            conversas: vec![lida, marcada, conversa("g@g.us", 2)],
            ..PortasFalsas::default()
        };
        conectado(&mut portas);
        assert_eq!(portas.fechados, ["lida@s.whatsapp.net"]);
    }

    #[test]
    fn modo_anonimo_aparece_na_dica_e_no_menu() {
        let mut portas = PortasFalsas {
            conversas: vec![conversa("g@g.us", 2)],
            ..PortasFalsas::default()
        };
        let mut nucleo = conectado(&mut portas);
        assert!(!nucleo.visual().anonimo_habilitado);
        nucleo.tratar(Entrada::Anonimo(true), t0() + ms(1000), &mut portas);
        assert!(nucleo.visual().anonimo_marcado);
        assert!(nucleo.visual().anonimo_habilitado);
        nucleo.vencer(t0() + ms(1500), &mut portas);
        assert_eq!(nucleo.visual().dica, "zap: 2 não lidas (modo anônimo)");
        let desligado = Entrada::Evento(Evento::Anonimo(ModoAnonimo { ligado: false }));
        nucleo.tratar(desligado, t0() + ms(2000), &mut portas);
        assert!(!nucleo.visual().anonimo_marcado);
        nucleo.vencer(t0() + ms(2500), &mut portas);
        assert_eq!(nucleo.visual().dica, "zap: 2 não lidas");
    }

    #[test]
    fn sem_conexao_fica_cinza_e_a_contagem_nao_muda_o_icone() {
        let mut portas = PortasFalsas {
            conversas: vec![conversa("g@g.us", 2)],
            ..PortasFalsas::default()
        };
        let mut nucleo = conectado(&mut portas);
        nucleo.tratar(Entrada::Anonimo(false), t0() + ms(900), &mut portas);
        nucleo.tratar(Entrada::Desconectado, t0() + ms(1000), &mut portas);
        nucleo.vencer(t0() + ms(1500), &mut portas);
        assert_eq!(
            nucleo.visual(),
            &Visual {
                icone: Icone::Cinza,
                dica: "zap: sem conexão com o zap serve".to_owned(),
                info: "Sem conexão com o zap serve".to_owned(),
                pausar: PAUSAR_UMA_HORA,
                pausar_amanha: true,
                anonimo_marcado: false,
                anonimo_habilitado: false,
            }
        );
    }

    #[test]
    fn falha_ao_ler_o_historico_mantem_o_icone() {
        let mut portas = PortasFalsas {
            conversas: vec![conversa("g@g.us", 2)],
            ..PortasFalsas::default()
        };
        let mut nucleo = conectado(&mut portas);
        portas.falha_leitura = true;
        let evento = Entrada::Evento(Evento::Conversa(SoJid::default()));
        nucleo.tratar(evento, t0() + ms(1000), &mut portas);
        nucleo.vencer(t0() + ms(1500), &mut portas);
        assert_eq!(portas.leituras, 1);
        assert_eq!(nucleo.visual().icone, Icone::Contador(2));
    }

    #[test]
    fn mensagem_nova_vira_notificacao() {
        let mut portas = PortasFalsas::default();
        let mut nucleo = conectado(&mut portas);
        nucleo.tratar(evento_mensagem(mensagem("A1", t0())), t0(), &mut portas);
        assert_eq!(
            portas.avisos,
            [Aviso {
                conversa: "g@g.us".to_owned(),
                titulo: "Futebol".to_owned(),
                corpo: "Marcos: oi".to_owned(),
                com_lida: true,
                chamada: None,
            }]
        );
    }

    #[test]
    fn a_mesma_mensagem_nao_notifica_de_novo() {
        let mut portas = PortasFalsas::default();
        let mut nucleo = conectado(&mut portas);
        for _ in 0..3 {
            // A mesma mensagem volta em edições e reações.
            nucleo.tratar(evento_mensagem(mensagem("A1", t0())), t0(), &mut portas);
        }
        assert_eq!(portas.avisos.len(), 1);
        assert_eq!(portas.resumos_lidos, 1);
    }

    #[test]
    fn minha_apagada_ou_sem_id_nem_le_o_historico() {
        let mut portas = PortasFalsas::default();
        let mut nucleo = conectado(&mut portas);
        let mut minha = mensagem("A1", t0());
        minha.de_mim = true;
        let mut apagada = mensagem("A2", t0());
        apagada.apagada = true;
        let sem_id = mensagem("", t0());
        for m in [minha, apagada, sem_id] {
            nucleo.tratar(evento_mensagem(m), t0(), &mut portas);
        }
        assert!(portas.avisos.is_empty());
        assert_eq!(portas.resumos_lidos, 0);
    }

    #[test]
    fn sem_servidor_de_notificacoes_nao_le_o_historico() {
        let mut portas = PortasFalsas::default();
        let mut nucleo = Nucleo::new(false, fuso());
        nucleo.tratar(Entrada::Conectado, t0(), &mut portas);
        nucleo.tratar(evento_mensagem(mensagem("A1", t0())), t0(), &mut portas);
        assert_eq!(portas.resumos_lidos, 0);
        assert!(portas.avisos.is_empty());
    }

    #[test]
    fn modo_anonimo_tira_o_botao_de_marcar_como_lida() {
        let mut portas = PortasFalsas::default();
        let mut nucleo = conectado(&mut portas);
        let ligado = Entrada::Evento(Evento::Anonimo(ModoAnonimo { ligado: true }));
        nucleo.tratar(ligado, t0(), &mut portas);
        nucleo.tratar(evento_mensagem(mensagem("A1", t0())), t0(), &mut portas);
        assert!(!portas.avisos[0].com_lida);
    }

    #[test]
    fn conversa_na_tela_com_a_janela_em_foco_nao_notifica() {
        let mut portas = PortasFalsas::default();
        let mut nucleo = conectado(&mut portas);
        let foco = Foco {
            conversa: "g@g.us".to_owned(),
            focada: true,
        };
        nucleo.tratar(Entrada::Evento(Evento::Foco(foco)), t0(), &mut portas);
        nucleo.tratar(evento_mensagem(mensagem("A1", t0())), t0(), &mut portas);
        assert!(portas.avisos.is_empty());
        let sem_foco = Foco {
            conversa: "g@g.us".to_owned(),
            focada: false,
        };
        nucleo.tratar(Entrada::Evento(Evento::Foco(sem_foco)), t0(), &mut portas);
        nucleo.tratar(evento_mensagem(mensagem("A2", t0())), t0(), &mut portas);
        assert_eq!(portas.avisos.len(), 1);
    }

    #[test]
    fn pausar_por_uma_hora_e_retomar_no_mesmo_item() {
        let mut portas = PortasFalsas::default();
        let mut nucleo = conectado(&mut portas);
        nucleo.tratar(Entrada::Menu(ItemMenu::Pausar), t0(), &mut portas);
        assert_eq!(nucleo.visual().pausar, "Retomar notificações");
        assert!(!nucleo.visual().pausar_amanha);
        assert_eq!(nucleo.prazo(), Some(t0() + PAUSA_CURTA));
        nucleo.tratar(evento_mensagem(mensagem("A1", t0())), t0(), &mut portas);
        assert!(portas.avisos.is_empty(), "pausado não notifica");
        nucleo.tratar(Entrada::Menu(ItemMenu::Pausar), t0() + ms(10), &mut portas);
        assert_eq!(nucleo.visual().pausar, "Pausar notificações por 1 hora");
        assert!(nucleo.visual().pausar_amanha);
        nucleo.tratar(
            evento_mensagem(mensagem("A2", t0())),
            t0() + ms(20),
            &mut portas,
        );
        assert_eq!(portas.avisos.len(), 1);
    }

    #[test]
    fn pausa_vencida_volta_o_menu_sozinha() {
        let mut portas = PortasFalsas::default();
        let mut nucleo = conectado(&mut portas);
        nucleo.tratar(Entrada::Menu(ItemMenu::Pausar), t0(), &mut portas);
        nucleo.vencer(t0() + PAUSA_CURTA, &mut portas);
        assert_eq!(nucleo.visual().pausar, PAUSAR_UMA_HORA);
        assert!(nucleo.visual().pausar_amanha);
        assert_eq!(nucleo.prazo(), None);
        // Vencida, o item volta a pausar.
        nucleo.tratar(
            Entrada::Menu(ItemMenu::Pausar),
            t0() + PAUSA_CURTA,
            &mut portas,
        );
        assert_eq!(nucleo.visual().pausar, RETOMAR);
    }

    #[test]
    fn pausar_ate_amanha_as_8_horas() {
        let mut portas = PortasFalsas::default();
        let mut nucleo = conectado(&mut portas);
        let noite: Timestamp = "2026-12-13T22:30:00-03:00".parse().expect("instante");
        nucleo.tratar(Entrada::Menu(ItemMenu::PausarAteAmanha), noite, &mut portas);
        let manha: Timestamp = "2026-12-14T08:00:00-03:00".parse().expect("instante");
        assert_eq!(nucleo.prazo(), Some(manha));
        assert_eq!(nucleo.visual().pausar, RETOMAR);
    }

    #[test]
    fn modo_anonimo_do_menu_pede_a_troca_ao_servico() {
        let mut portas = PortasFalsas::default();
        let mut nucleo = conectado(&mut portas);
        nucleo.tratar(Entrada::Menu(ItemMenu::Anonimo), t0(), &mut portas);
        nucleo.tratar(Entrada::Anonimo(true), t0(), &mut portas);
        nucleo.tratar(Entrada::Menu(ItemMenu::Anonimo), t0(), &mut portas);
        assert_eq!(
            portas.pedidos,
            [Pedido::DefinirAnonimo(true), Pedido::DefinirAnonimo(false)]
        );
    }

    #[test]
    fn abrir_e_clique_no_icone_mostram_a_janela() {
        let mut portas = PortasFalsas::default();
        let mut nucleo = conectado(&mut portas);
        nucleo.tratar(Entrada::Menu(ItemMenu::Abrir), t0(), &mut portas);
        assert_eq!(portas.janelas, 1);
    }

    #[test]
    fn sair_encerra_o_laco() {
        let mut portas = PortasFalsas::default();
        let mut nucleo = conectado(&mut portas);
        assert_eq!(
            nucleo.tratar(Entrada::Menu(ItemMenu::Sair), t0(), &mut portas),
            Fluxo::Sair
        );
    }

    #[test]
    fn marcar_como_lida_pede_ao_servico() {
        let mut portas = PortasFalsas::default();
        let mut nucleo = conectado(&mut portas);
        let acao = Acao {
            conversa: "g@g.us".to_owned(),
            chave: "lida".to_owned(),
            chamada: None,
        };
        nucleo.tratar(Entrada::Acao(acao), t0(), &mut portas);
        assert_eq!(portas.pedidos, [Pedido::Lida("g@g.us".to_owned())]);
        assert_eq!(portas.janelas, 0);
    }

    /// Responde as tentativas de abrir até o núcleo parar; devolve quantas saíram.
    fn responder_aberturas(
        nucleo: &mut Nucleo,
        portas: &mut PortasFalsas,
        ok: impl Fn(u32) -> bool,
    ) -> u32 {
        let mut agora = t0();
        let mut enviadas = 0;
        while let Some(Pedido::Abrir {
            conversa,
            tentativa,
        }) = portas.pedidos.pop()
        {
            enviadas += 1;
            let resposta = Entrada::Aberta {
                conversa,
                tentativa,
                ok: ok(tentativa),
            };
            nucleo.tratar(resposta, agora, portas);
            match nucleo.prazo() {
                Some(prazo) => {
                    assert_eq!(prazo, agora + ms(700));
                    agora = prazo;
                    nucleo.vencer(agora, portas);
                }
                None => break,
            }
        }
        enviadas
    }

    #[test]
    fn clique_na_notificacao_abre_a_janela_e_pede_a_conversa() {
        let mut portas = PortasFalsas::default();
        let mut nucleo = conectado(&mut portas);
        let acao = Acao {
            conversa: "g@g.us".to_owned(),
            chave: "default".to_owned(),
            chamada: None,
        };
        nucleo.tratar(Entrada::Acao(acao), t0(), &mut portas);
        assert_eq!(portas.janelas, 1);
        assert_eq!(
            portas.pedidos,
            [Pedido::Abrir {
                conversa: "g@g.us".to_owned(),
                tentativa: 0,
            }]
        );
        // Insiste até a quarta tentativa mesmo com a janela respondendo.
        assert_eq!(responder_aberturas(&mut nucleo, &mut portas, |_| true), 4);
    }

    #[test]
    fn abrir_a_conversa_desiste_depois_de_10_tentativas() {
        let mut portas = PortasFalsas::default();
        let mut nucleo = conectado(&mut portas);
        let acao = Acao {
            conversa: "g@g.us".to_owned(),
            chave: "default".to_owned(),
            chamada: None,
        };
        nucleo.tratar(Entrada::Acao(acao), t0(), &mut portas);
        assert_eq!(responder_aberturas(&mut nucleo, &mut portas, |_| false), 10);
        assert_eq!(nucleo.prazo(), None);
    }

    #[test]
    fn lembra_2000_mensagens_e_esquece_as_mais_antigas() {
        let mut vistas = Vistas::default();
        for i in 0..2000 {
            assert!(!vistas.ja_vista(format!("g/{i}")));
        }
        assert!(vistas.ja_vista("g/0".to_owned()));
        assert!(!vistas.ja_vista("g/2000".to_owned()));
        assert!(
            !vistas.ja_vista("g/0".to_owned()),
            "a mais antiga foi esquecida"
        );
    }

    const ANA: &str = "5500000000001@s.whatsapp.net";

    fn chamada(estado: &str, id: &str) -> Entrada {
        Entrada::Evento(Evento::Chamada(EstadoChamada {
            estado: estado.to_owned(),
            id: id.to_owned(),
            com: ANA.to_owned(),
            ..EstadoChamada::default()
        }))
    }

    /// Núcleo conectado, com a conversa da Ana no histórico.
    fn com_ana(portas: &mut PortasFalsas) -> Nucleo {
        let nucleo = conectado(portas);
        portas.resumos.insert(
            ANA.to_owned(),
            ResumoConversa {
                jid: ANA.to_owned(),
                nome: "Ana".to_owned(),
                tipo: "direta".to_owned(),
                ..ResumoConversa::default()
            },
        );
        nucleo
    }

    fn acao_da_chamada(chave: &str) -> Entrada {
        Entrada::Acao(Acao {
            conversa: ANA.to_owned(),
            chave: chave.to_owned(),
            chamada: Some("C1".to_owned()),
        })
    }

    #[test]
    fn aviso_chamada_tocando_notifica_uma_vez_com_o_nome() {
        let mut portas = PortasFalsas::default();
        let mut nucleo = com_ana(&mut portas);
        nucleo.tratar(chamada("tocando", "C1"), t0(), &mut portas);
        nucleo.tratar(chamada("tocando", "C1"), t0(), &mut portas);
        assert_eq!(
            portas.avisos,
            [Aviso {
                conversa: ANA.to_owned(),
                titulo: "Ana".to_owned(),
                corpo: "Chamada de voz · conta pessoal".to_owned(),
                com_lida: false,
                chamada: Some("C1".to_owned()),
            }]
        );
    }

    #[test]
    fn aviso_chamada_de_video_diz_que_e_de_video() {
        let mut portas = PortasFalsas::default();
        let mut nucleo = com_ana(&mut portas);
        let video = Entrada::Evento(Evento::Chamada(EstadoChamada {
            estado: "tocando".to_owned(),
            id: "C1".to_owned(),
            com: ANA.to_owned(),
            video: true,
            ..EstadoChamada::default()
        }));
        nucleo.tratar(video, t0(), &mut portas);
        assert_eq!(
            portas
                .avisos
                .iter()
                .map(|a| a.corpo.as_str())
                .collect::<Vec<_>>(),
            ["Chamada de vídeo · conta pessoal"]
        );
    }

    #[test]
    fn aviso_chamada_sem_conversa_mostra_o_numero() {
        let mut portas = PortasFalsas::default();
        let mut nucleo = conectado(&mut portas);
        nucleo.tratar(chamada("tocando", "C1"), t0(), &mut portas);
        assert_eq!(portas.avisos[0].titulo, "+5500000000001");
    }

    #[test]
    fn aviso_chamada_fecha_quando_para_de_tocar() {
        let mut portas = PortasFalsas::default();
        let mut nucleo = com_ana(&mut portas);
        nucleo.tratar(chamada("tocando", "C1"), t0(), &mut portas);
        nucleo.tratar(chamada("em_chamada", "C1"), t0(), &mut portas);
        nucleo.tratar(chamada("encerrada", "C1"), t0(), &mut portas);
        assert_eq!(portas.chamadas_fechadas, ["C1"]);
    }

    #[test]
    fn aviso_chamada_fecha_quando_o_servico_cai() {
        let mut portas = PortasFalsas::default();
        let mut nucleo = com_ana(&mut portas);
        nucleo.tratar(chamada("tocando", "C1"), t0(), &mut portas);
        nucleo.tratar(Entrada::Desconectado, t0(), &mut portas);
        assert_eq!(portas.chamadas_fechadas, ["C1"]);
    }

    #[test]
    fn aviso_chamada_feita_ou_em_pausa_nao_notifica() {
        let mut portas = PortasFalsas::default();
        let mut nucleo = com_ana(&mut portas);
        nucleo.tratar(chamada("chamando", "C1"), t0(), &mut portas);
        nucleo.tratar(Entrada::Menu(ItemMenu::Pausar), t0(), &mut portas);
        nucleo.tratar(chamada("tocando", "C2"), t0(), &mut portas);
        assert_eq!(portas.avisos, []);
    }

    #[test]
    fn aviso_chamada_atender_pede_a_rota_e_abre_a_conversa() {
        let mut portas = PortasFalsas::default();
        let mut nucleo = com_ana(&mut portas);
        nucleo.tratar(acao_da_chamada("atender"), t0(), &mut portas);
        assert_eq!(
            portas.pedidos,
            [
                Pedido::Atender("C1".to_owned()),
                Pedido::Abrir {
                    conversa: ANA.to_owned(),
                    tentativa: 0,
                },
            ]
        );
        assert_eq!(portas.janelas, 1);
    }

    #[test]
    fn aviso_chamada_recusar_so_pede_a_rota() {
        let mut portas = PortasFalsas::default();
        let mut nucleo = com_ana(&mut portas);
        nucleo.tratar(acao_da_chamada("recusar"), t0(), &mut portas);
        assert_eq!(portas.pedidos, [Pedido::Recusar("C1".to_owned())]);
        assert_eq!(portas.janelas, 0);
    }

    #[test]
    fn aviso_chamada_clique_no_corpo_abre_a_conversa() {
        let mut portas = PortasFalsas::default();
        let mut nucleo = com_ana(&mut portas);
        nucleo.tratar(acao_da_chamada("default"), t0(), &mut portas);
        assert_eq!(
            portas.pedidos,
            [Pedido::Abrir {
                conversa: ANA.to_owned(),
                tentativa: 0,
            }]
        );
        assert_eq!(portas.janelas, 1);
    }
}
