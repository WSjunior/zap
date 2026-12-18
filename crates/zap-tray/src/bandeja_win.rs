//! A bandeja no Windows: a thread Win32 com o ícone na área de notificação (`tray-icon`, menu do
//! `muda`) e os toasts, no lugar da thread do D-Bus do Linux.
//!
//! A thread roda a fila de mensagens do Windows (o ícone e o menu vivem nela). O laço manda os
//! comandos por um canal e acorda a thread com uma mensagem; um relógio de 1 s cobre as
//! mensagens que se perdem enquanto o menu está aberto. Os cliques no menu e no ícone voltam ao
//! laço como [`Entrada::Menu`], e os dos toasts como [`Entrada::Acao`].

use std::path::PathBuf;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::mpsc::{self, Receiver, SendError, Sender, TryRecvError};
use std::sync::{Arc, OnceLock};

use tray_icon::menu::{CheckMenuItem, Menu, MenuEvent, MenuItem, PredefinedMenuItem};
use tray_icon::{Icon, MouseButton, MouseButtonState, TrayIcon, TrayIconBuilder, TrayIconEvent};

use crate::avisos::Notificador;
use crate::icones::rgba;
use crate::laco::{ComandoBandeja, ErroTray};
use crate::menu::{ID_INFO, Linha, id, item_do_id, linhas};
use crate::nucleo::{Entrada, ItemMenu, Visual};
use crate::win32;

/// O relógio que garante uma volta da fila mesmo com o menu aberto.
const RELOGIO_MS: u32 = 1000;

/// O lado do laço do canal de comandos: manda e acorda a thread da bandeja.
#[derive(Debug, Clone)]
pub(crate) struct Envio {
    canal: Sender<ComandoBandeja>,
    thread: Arc<OnceLock<u32>>,
}

impl Envio {
    /// Manda o comando à thread da bandeja.
    pub(crate) fn send(&self, comando: ComandoBandeja) -> Result<(), SendError<ComandoBandeja>> {
        self.canal.send(comando)?;
        if let Some(thread) = self.thread.get() {
            // Falha só com a thread já fora: o comando fica no canal, sem efeito.
            let _ = win32::acordar(*thread);
        }
        Ok(())
    }
}

/// O lado da thread da bandeja do canal de comandos.
#[derive(Debug)]
pub(crate) struct Recebe {
    canal: Receiver<ComandoBandeja>,
    thread: Arc<OnceLock<u32>>,
}

/// O canal de comandos entre o laço e a thread da bandeja.
pub(crate) fn canal() -> (Envio, Recebe) {
    let (envio, recebe) = mpsc::channel();
    let thread = Arc::new(OnceLock::new());
    (
        Envio {
            canal: envio,
            thread: Arc::clone(&thread),
        },
        Recebe {
            canal: recebe,
            thread,
        },
    )
}

/// A thread da bandeja: põe o ícone, liga os toasts, avisa a partida e atende os comandos do laço
/// até o [`ComandoBandeja::Encerrar`] (ou o canal fechar).
pub(crate) fn atender(
    visual: Visual,
    icone: PathBuf,
    entradas: Sender<Entrada>,
    comandos: Recebe,
    partida: &Sender<Result<bool, ErroTray>>,
) {
    win32::preparar_fila();
    let _ = comandos.thread.set(win32::id_da_thread());
    let mut bandeja = match Bandeja::new(visual, &entradas) {
        Ok(bandeja) => bandeja,
        Err(erro) => {
            let _ = partida.send(Err(ErroTray::Bandeja(erro)));
            return;
        }
    };
    let mut notificador = match Notificador::conectar(&icone, entradas) {
        Ok(notificador) => Some(notificador),
        Err(erro) => {
            log::warn!("notificações indisponíveis: {erro}");
            None
        }
    };
    let _ = partida.send(Ok(notificador.is_some()));
    win32::ligar_relogio(RELOGIO_MS);
    loop {
        loop {
            match comandos.canal.try_recv() {
                Ok(ComandoBandeja::Desenhar(visual)) => bandeja.mostrar(visual),
                Ok(ComandoBandeja::Aviso(aviso)) => {
                    if let Some(notificador) = &mut notificador {
                        notificador.tratar(aviso);
                    }
                }
                Ok(ComandoBandeja::Encerrar) | Err(TryRecvError::Disconnected) => return,
                Err(TryRecvError::Empty) => break,
            }
        }
        if !win32::esperar_mensagem() {
            return;
        }
        bandeja.conferir_marca();
    }
}

/// O ícone na bandeja com o menu.
struct Bandeja {
    icone: TrayIcon,
    visual: Visual,
    /// O "Modo anônimo" do menu atual: o Windows troca a marca no clique, antes de o serviço
    /// confirmar, e a [`Bandeja::conferir_marca`] a devolve ao que o visual diz.
    anonimo: Option<CheckMenuItem>,
    /// Algum item do menu foi clicado desde a última conferência.
    clicado: Arc<AtomicBool>,
}

impl Bandeja {
    fn new(visual: Visual, entradas: &Sender<Entrada>) -> Result<Self, tray_icon::Error> {
        let clicado = Arc::new(AtomicBool::new(false));
        let envio = entradas.clone();
        let marca = Arc::clone(&clicado);
        MenuEvent::set_event_handler(Some(Arc::new(move |evento: MenuEvent| {
            marca.store(true, Ordering::Relaxed);
            if let Some(item) = item_do_id(evento.id.as_ref()) {
                // O laço já saiu: o tray está fechando.
                let _ = envio.send(Entrada::Menu(item));
            }
        })));
        let envio = entradas.clone();
        // O clique esquerdo no ícone abre a janela; o direito abre o menu.
        TrayIconEvent::set_event_handler(Some(move |evento: TrayIconEvent| {
            if let TrayIconEvent::Click {
                button: MouseButton::Left,
                button_state: MouseButtonState::Up,
                ..
            } = evento
            {
                let _ = envio.send(Entrada::Menu(ItemMenu::Abrir));
            }
        }));
        let (menu, anonimo) = montar_menu(&visual);
        let mut construtor = TrayIconBuilder::new()
            .with_id("zap")
            .with_tooltip(&visual.dica)
            .with_menu(Box::new(menu))
            .with_menu_on_left_click(false);
        if let Some(icone) = desenhar(&visual) {
            construtor = construtor.with_icon(icone);
        }
        Ok(Self {
            icone: construtor.build()?,
            visual,
            anonimo,
            clicado,
        })
    }

    /// Troca o que o ícone e o menu mostram.
    fn mostrar(&mut self, visual: Visual) {
        if visual.icone != self.visual.icone
            && let Some(icone) = desenhar(&visual)
            && let Err(erro) = self.icone.set_icon(Some(icone))
        {
            log::warn!("não foi possível trocar o ícone: {erro}");
        }
        if visual.dica != self.visual.dica
            && let Err(erro) = self.icone.set_tooltip(Some(&visual.dica))
        {
            log::warn!("não foi possível trocar a dica do ícone: {erro}");
        }
        if linhas(&visual) != linhas(&self.visual) {
            let (menu, anonimo) = montar_menu(&visual);
            self.icone.set_menu(Some(Box::new(menu)));
            self.anonimo = anonimo;
        }
        self.visual = visual;
    }

    /// Depois de um clique no menu, põe a marca do modo anônimo de volta no que o visual diz: ela
    /// só muda quando o serviço confirma a troca.
    fn conferir_marca(&self) {
        if self.clicado.swap(false, Ordering::Relaxed)
            && let Some(anonimo) = &self.anonimo
        {
            anonimo.set_checked(self.visual.anonimo_marcado);
        }
    }
}

impl Drop for Bandeja {
    fn drop(&mut self) {
        // Solta o canal do laço guardado no tratador global do menu.
        MenuEvent::set_event_handler(None);
    }
}

/// O menu do `visual` e o item do modo anônimo dele.
fn montar_menu(visual: &Visual) -> (Menu, Option<CheckMenuItem>) {
    let menu = Menu::new();
    let mut anonimo = None;
    for linha in linhas(visual) {
        let anexado = match linha {
            Linha::Item {
                rotulo,
                item,
                habilitado,
            } => {
                let id = item.map_or(ID_INFO, id);
                menu.append(&MenuItem::with_id(id, rotulo, habilitado, None))
            }
            Linha::Marca {
                rotulo,
                item,
                habilitado,
                marcado,
            } => {
                let marca = CheckMenuItem::with_id(id(item), rotulo, habilitado, marcado, None);
                let anexado = menu.append(&marca);
                anonimo = Some(marca);
                anexado
            }
            Linha::Separador => menu.append(&PredefinedMenuItem::separator()),
        };
        if let Err(erro) = anexado {
            log::warn!("item do menu não entrou: {erro}");
        }
    }
    (menu, anonimo)
}

/// O ícone do `visual` em RGBA.
fn desenhar(visual: &Visual) -> Option<Icon> {
    let imagem = match rgba(visual.icone.png()) {
        Ok(imagem) => imagem,
        Err(erro) => {
            log::warn!("ícone inválido: {erro}");
            return None;
        }
    };
    let (largura, altura) = imagem.dimensions();
    Icon::from_rgba(imagem.into_raw(), largura, altura)
        .inspect_err(|erro| log::warn!("ícone inválido: {erro}"))
        .ok()
}
