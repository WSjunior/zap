//! Apoio dos testes do serviço: o motor falso (do crate `zap-motor-falso`) e o ambiente do
//! gravador.

use std::path::{Path, PathBuf};
use std::sync::Arc;

use jiff::Timestamp;
use jiff::tz::TimeZone;
use tempfile::TempDir;
use wacore_binary::Jid;
use waproto::whatsapp as wa;

use zap_api::Evento;
use zap_historico::{Chave, Historico};
use zap_motor_contrato::{GravadorDuravel, InfoMensagem, MensagemRecebida, OrigemMensagem};
use zap_motor_falso::Chamada;
use zap_regras::agente::Politica;
use zap_servico::{
    Assinatura, ExtensaoGravacao, Gravador, Publicador, Relogio, SemExtensao, Servico,
};

pub(crate) use zap_motor_falso::{DownloadFalso, LID_PROPRIO, MotorFalso, TELEFONE_PROPRIO};

/// O grupo dos testes.
pub(crate) const GRUPO: &str = "120363000000000001@g.us";

/// O participante dos testes.
pub(crate) const MARCOS: &str = "556299990000@s.whatsapp.net";

/// A conversa direta pelo `@lid` dos testes.
pub(crate) const LIA_LID: &str = "100000000000031@lid";

/// O telefone da mesma pessoa.
pub(crate) const LIA_PN: &str = "551190000031@s.whatsapp.net";

/// Chave fixa do histórico dos testes.
pub(crate) const CHAVE: Chave = Chave::de_bytes([0x5a; 32]);

/// O dono fictício da conta de agente.
pub(crate) const DONO_AGENTE: &str = "5511900000001@s.whatsapp.net";

/// O remetente fictício dos menus interativos.
pub(crate) const BOT_INTERACAO: &str = "5511900000002@s.whatsapp.net";

/// O grupo fictício autorizado na conta de agente.
pub(crate) const GRUPO_AGENTE: &str = "120363000000000077@g.us";

/// Abre o histórico para escrita.
pub(crate) fn abrir_historico(caminho: &Path) -> Historico {
    Historico::abrir(caminho, &CHAVE).expect("abrir histórico")
}

/// Abre o histórico só para leitura.
pub(crate) fn abrir_leitura(caminho: &Path) -> Historico {
    Historico::abrir_leitura(caminho, &CHAVE).expect("abrir para leitura")
}

/// A política da conta de agente dos testes: o dono, os `autorizados` e o grupo autorizado.
pub(crate) fn politica(autorizados: &[&str]) -> Politica {
    let autorizados: Vec<String> = autorizados.iter().map(|a| (*a).to_owned()).collect();
    Politica::nova(DONO_AGENTE, &autorizados, &[GRUPO_AGENTE.to_owned()]).expect("política")
}

/// O fuso fixo dos testes.
pub(crate) fn sao_paulo() -> TimeZone {
    TimeZone::get("America/Sao_Paulo").expect("fuso")
}

/// Relógio parado num instante.
pub(crate) struct RelogioFixo(pub(crate) Timestamp);

impl Relogio for RelogioFixo {
    fn agora(&self) -> Timestamp {
        self.0
    }

    fn fuso(&self) -> jiff::tz::TimeZone {
        crate::apoio::sao_paulo()
    }
}

/// Gravador com o motor falso, um histórico cifrado temporário (a conexão de escrita e a só de
/// leitura), relógio parado em 1000 e uma assinatura dos eventos.
pub(crate) struct Ambiente {
    pub(crate) motor: Arc<MotorFalso>,
    /// A conexão de escrita do serviço, para preparar e conferir o banco.
    pub(crate) historico: Arc<Historico>,
    pub(crate) gravador: Gravador,
    eventos: Assinatura,
    caminho: PathBuf,
    _pasta: TempDir,
}

impl Ambiente {
    /// Ambiente sem extensão da gravação.
    pub(crate) fn novo() -> Self {
        Self::com_extensao(Arc::new(SemExtensao))
    }

    /// Ambiente com a extensão da gravação.
    pub(crate) fn com_extensao(extensao: Arc<dyn ExtensaoGravacao>) -> Self {
        let pasta = tempfile::tempdir().expect("pasta temporária");
        let caminho = pasta.path().join("historico.db");
        let historico = Arc::new(abrir_historico(&caminho));
        let motor = Arc::new(MotorFalso::default());
        let (gravador, eventos) = montar(&motor, &historico, &caminho, extensao);
        Self {
            motor,
            historico,
            gravador,
            eventos,
            caminho,
            _pasta: pasta,
        }
    }

    /// Troca o gravador por um novo sobre o mesmo histórico e o mesmo motor, como numa nova
    /// subida do `serve`: o estado em memória do anterior se perde, o banco fica.
    pub(crate) fn reiniciar(&mut self) {
        let (gravador, eventos) = montar(
            &self.motor,
            &self.historico,
            &self.caminho,
            Arc::new(SemExtensao),
        );
        self.gravador = gravador;
        self.eventos = eventos;
    }

    /// Executa SQL direto no banco por outra conexão (gatilho de falha injetada, por exemplo).
    pub(crate) fn executar_sql(&self, sql: &str) {
        let conexao = rusqlite::Connection::open(&self.caminho).expect("outra conexão");
        conexao
            .execute_batch(&format!("PRAGMA key = \"x'{}'\";", CHAVE.hex()))
            .expect("chave");
        conexao.execute_batch(sql).expect(sql);
    }

    /// Grava uma mensagem pelo gancho de durabilidade, como o motor faz antes do ACK.
    pub(crate) async fn gravar(&self, mensagem: MensagemRecebida) {
        self.gravador
            .gravar_lote(&[mensagem])
            .await
            .expect("gravar o lote");
    }

    /// A primeira linha da consulta, em texto (vazia quando não há linha).
    pub(crate) fn linha(&self, consulta: &str) -> Vec<String> {
        let resultado = self.historico.consultar(consulta, 1).expect(consulta);
        resultado.linhas.into_iter().next().unwrap_or_default()
    }

    /// O próximo evento já publicado com o nome pedido, descartando os outros.
    ///
    /// # Panics
    ///
    /// Quando nenhum evento publicado tem o nome.
    pub(crate) fn proximo(&mut self, nome: &str) -> Arc<Evento> {
        while let Some(evento) = self.eventos.tentar_receber() {
            if evento.nome() == nome {
                return evento;
            }
        }
        panic!("evento {nome:?} não publicado");
    }

    /// Os nomes dos eventos publicados ainda não lidos.
    pub(crate) fn publicados(&mut self) -> Vec<&'static str> {
        let mut nomes = Vec::new();
        while let Some(evento) = self.eventos.tentar_receber() {
            nomes.push(evento.nome());
        }
        nomes
    }

    /// Os métodos chamados no motor, sem as leituras da identidade da conta.
    pub(crate) fn chamadas_ao_motor(&self) -> Vec<Chamada> {
        self.motor
            .chamadas()
            .into_iter()
            .filter(|c| !matches!(c.metodo, "eu" | "meu_lid"))
            .collect()
    }
}

/// O gravador e a assinatura dos eventos de um serviço sobre a conexão de escrita dada e uma
/// conexão só de leitura nova do mesmo arquivo.
fn montar(
    motor: &Arc<MotorFalso>,
    escrita: &Arc<Historico>,
    caminho: &Path,
    extensao: Arc<dyn ExtensaoGravacao>,
) -> (Gravador, Assinatura) {
    let leitura = Arc::new(abrir_leitura(caminho));
    let publicador = Publicador::default();
    let eventos = publicador.assinar(1000);
    let relogio = Timestamp::from_second(1000).expect("instante fixo");
    let servico = Servico::novo(
        motor.clone(),
        Arc::clone(escrita),
        leitura,
        publicador,
        Arc::new(RelogioFixo(relogio)),
    );
    (Gravador::novo(servico, extensao), eventos)
}

/// JID a partir do texto.
pub(crate) fn jid(texto: &str) -> Jid {
    texto.parse().expect("JID dos testes")
}

/// Mensagem montada a partir da padrão.
pub(crate) fn com(montar: impl FnOnce(&mut wa::Message)) -> wa::Message {
    let mut mensagem = wa::Message::default();
    montar(&mut mensagem);
    mensagem
}

/// Texto simples.
pub(crate) fn texto(conteudo: &str) -> wa::Message {
    com(|m| m.conversation = Some(conteudo.to_owned()))
}

/// Chave de uma mensagem do grupo.
pub(crate) fn chave(id: &str) -> wa::MessageKey {
    let mut chave = wa::MessageKey::default();
    chave.remote_jid = Some(GRUPO.to_owned());
    chave.id = Some(id.to_owned());
    chave
}

/// Mensagem no grupo, com o nome "Marcos".
pub(crate) fn msg_grupo(
    id: &str,
    de: &str,
    de_mim: bool,
    em: i64,
    mensagem: wa::Message,
) -> MensagemRecebida {
    MensagemRecebida {
        mensagem: Arc::new(mensagem),
        info: InfoMensagem {
            origem: OrigemMensagem {
                chat: jid(GRUPO),
                remetente: jid(de),
                de_mim,
                grupo: true,
                ..OrigemMensagem::default()
            },
            id: id.to_owned(),
            push_name: "Marcos".to_owned(),
            em,
            ..InfoMensagem::default()
        },
        expiracao_efemera: None,
    }
}
