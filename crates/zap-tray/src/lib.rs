//! Ícone da bandeja do zapPessoal (camada 2): o `zap tray`.
//!
//! StatusNotifierItem (pelo `ksni`) com o contador de não lidas e o menu (abrir, informações,
//! pausar por 1 hora ou até amanhã, modo anônimo e sair); notificações D-Bus, uma por conversa,
//! com as ações "Abrir" e "Marcar como lida"; e o `zap-cliente` aberto por `systemd-run`.
//!
//! No Windows, o mesmo pelo Win32: o ícone na área de notificação (`tray-icon`), toasts do WinRT
//! no lugar das notificações D-Bus e o `zap-cliente.exe` aberto solto, sem console.
//!
//! O tray fala com o serviço só pelo socket da conta (`zap-sock`): eventos SSE de `/eventos`,
//! `/anonimo`, `/lida` e `/abrir`. O contador lê o `historico.db` em modo leitura
//! (`zap-historico`), no máximo uma vez a cada 500 ms.
//!
//! # Notificações pelo `zbus`
//!
//! As notificações falam com o `org.freedesktop.Notifications` pelo `zbus` direto, não pelo
//! `notify-rust`: o tray precisa de uma notificação por conversa (substituída pelo ID), fechar a
//! de uma conversa lida em outro lugar e ouvir os cliques de todas numa escuta só. Já o
//! `notify-rust` espera a ação de cada notificação num handle próprio e traz o `zbus` 6, enquanto
//! o `ksni` usa o 5: pelo `zbus` 5 direto, o binário `zap`, que leva o tray, fica com um só.
//!
//! # Organização
//!
//! A lógica (o que mostra, quando notifica e o que cada item do menu dispara) fica no núcleo,
//! sem D-Bus nem socket, com o instante recebido como argumento e os efeitos saindo por uma
//! trait; o ícone, as notificações, o socket e a janela são as pontas finas em volta dele.

mod avisos;
#[cfg(unix)]
mod bandeja;
#[cfg(windows)]
mod bandeja_win;
mod icones;
mod janela;
mod laco;
#[cfg(any(windows, test))]
mod menu;
mod nucleo;
#[cfg(windows)]
mod win32;

#[cfg(windows)]
pub use avisos::{ErroAviso, informar, perguntar_atualizacao};
pub use icones::ICONE_BASE;
pub use janela::{ErroJanela, abrir_janela, procurar_no_path};
pub use laco::{ErroTray, Opcoes, rodar};
