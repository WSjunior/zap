//! Serviço de uma conta do zapPessoal (camada 2).
//!
//! Grava os eventos do motor no histórico, executa as ações e os envios (mídia, fotos, agenda,
//! automação, envios dos agentes e a ponte de agente) e serve a API HTTP/SSE no socket Unix
//! da conta. Fala com o motor só pelo `zap-motor-contrato` e com o socket da outra conta pelo
//! `zap-sock`.
//!
//! # Esqueleto
//!
//! [`Servico`] junta o que todas as áreas usam: o motor (`Arc<dyn Motor>`), o histórico (síncrono,
//! chamado pelo pool de bloqueio do tokio, numa conexão de escrita e numa só de leitura), o
//! [`Publicador`] dos eventos e o [`Relogio`]. Cada
//! área é um módulo que recebe um [`Servico`]:
//!
//! | Área | Módulo | Tarefa |
//! | --- | --- | --- |
//! | Gravação dos eventos do motor | [`Gravador`] (`gravador`) | 5.1 |
//! | Publicação dos eventos para a página e o tray | [`Publicador`] (`eventos`) | 5.1 |
//! | Ações, envios, interações e automação | `acoes` | 5.2, pela [`ExtensaoGravacao`] na gravação |
//! | Mídia, fotos e reenvio de mídia | `midia` | 5.3 |
//! | Servidor HTTP e SSE no socket da conta | [`Servidor`] (`servidor`) | 5.4, assinando o [`Publicador`] |
//! | Ponte de agente (fila, aprovações, menções) | [`Agente`] (`agente`) | pela [`ExtensaoGravacao`] na gravação |
//! | Ligações de voz (estado, prazos, registro) | [`Chamadas`] (`chamadas`) | pelo [`Gravador`], com o áudio da [`PontaAudio`] |
//!
//! O que a gravação dispara fora do histórico entra pela [`ExtensaoGravacao`]: antes de gravar
//! (escolha de aprovação, citação de lista de aprovação) e depois do commit de cada mensagem
//! inserida (interações, resposta automática, menção ao agente). Sem as tarefas seguintes, o
//! serviço usa [`SemExtensao`].

mod acoes;
mod agenda;
mod agente;
mod arquivo;
mod automacao;
mod banco;
mod chamadas;
mod conexao;
mod configuracao;
mod envio_unico;
mod erro;
mod eventos;
mod fotos;
mod gravador;
mod midia;
mod servico;
mod servidor;
mod tarefa;

pub use acoes::{
    Acoes, ESPERA_RECONEXAO, EnvioMidia, ErroAcao, ExtensaoAcoes, Ffmpeg, FotoAgentes,
    MENCAO_TODOS, PerfilAgentes, Preparada, PreparadorMidia, Voz,
};
pub use agenda::{Agendador, ContasDeAgente, EnvioAgendado};
pub use agente::{Agente, ExtensaoAgente, FontePolitica, PonteChamadas};
pub use automacao::{AutomacaoConversas, INTERVALO_AUTOMACAO};
pub use chamadas::{
    Chamadas, Entrada, ErroChamada, Ligacao, PRAZO_ATENDER, PRAZO_TOQUE, PontaAudio,
    ResultadoLigacao, SemAudio,
};
pub use conexao::{Conexao, PedidoConexao};
pub use configuracao::{Configuracao, ErroConfiguracao};
pub use erro::ErroServico;
pub use eventos::{Assinatura, BUFFER_ASSINANTE, Publicador};
pub use fotos::{
    BaixadorFoto, BaixadorHttp, ErroBaixarFoto, ErroFoto, ErroPreparo, FotoQuadrada, Fotos,
    LIMITE_FOTO, PreparadorFoto, VALIDADE_FOTO,
};
pub use gravador::{
    AntesDeGravar, Encerramento, ErroRessincronizacao, ExtensaoGravacao, Gravador,
    MensagemInserida, Pendencia, SemExtensao,
};
pub use midia::{ArquivoMidia, ErroMidia, LIMITE_CACHE, Midias, QuadroDeVideo, QuadroPeloFfmpeg};
pub use servico::{Relogio, RelogioSistema, Servico};
pub use servidor::{Api, Conta, ErroSocket, Escuta, Papel, Servidor, Trava, travar_instancia};
