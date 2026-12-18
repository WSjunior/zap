//! As outras contas na barra da esquerda, acima da foto da conta mostrada: o clique troca a
//! conta desta janela, e o "+" cria mais uma, que aparece aqui no QR code.

use std::collections::HashMap;
use std::path::{Path, PathBuf};
use std::process::Command;
use std::sync::Arc;
use std::time::Duration;

use gpui::{
    AnyElement, App, Context, FontWeight, Global, Image, MouseButton, MouseDownEvent, SharedString,
    Task, Window, div, prelude::*, px,
};

use zap_regras::contas;
use zap_sock::Notificacao;

use crate::api::Sessao;
use crate::app::{ItemMenu, Menu, Zap, formato_imagem};
use crate::eventos::Escuta;
use crate::modelo::contas::{
    ContaDaPasta, Releitura, ResumoConta, contas_da_pasta, foto, nao_lidas, releitura,
};
use crate::ui::comum::{avatar, dica};
use crate::ui::icone::{Icone, icone};

/// Quanto esperar por mais eventos antes de reler a conta: uma rajada vira uma leitura só.
const JUNTAR_EVENTOS: Duration = Duration::from_millis(700);

/// O comando `zap`, ao lado do cliente ou no `PATH`.
const COMANDO: &str = "zap";

/// Outra conta deste computador.
pub(crate) struct OutraConta {
    nome: String,
    resumo: ResumoConta,
    foto: Option<Arc<Image>>,
    /// O serviço da conta não está respondendo.
    parada: bool,
    /// Acompanha os eventos do serviço; soltar os dois encerra a escuta.
    _escuta: (Escuta, Task<()>),
}

impl Zap {
    /// Confere quais contas existem e quais são de agente: as novas entram na barra e as
    /// removidas saem.
    pub(crate) fn atualizar_contas(&mut self, cx: &mut Context<Self>) {
        let raiz = self.local.raiz.clone();
        cx.spawn(async move |this, cx| {
            let lista = cx
                .background_spawn(async move { contas_da_pasta(&raiz) })
                .await;
            match lista {
                Ok(lista) => {
                    this.update(cx, |zap, cx| zap.receber_contas(lista, cx))
                        .ok();
                }
                Err(erro) => log::warn!("contas: {erro}"),
            }
        })
        .detach();
    }

    fn receber_contas(&mut self, lista: Vec<ContaDaPasta>, cx: &mut Context<Self>) {
        self.contas_de_agente = lista
            .iter()
            .filter(|c| c.agente)
            .map(|c| c.nome.clone())
            .collect();
        let mut antes = std::mem::take(&mut self.outras_contas);
        let nomes = lista.into_iter().map(|c| c.nome);
        for nome in nomes.filter(|n| *n != self.local.nome) {
            if let Some(i) = antes.iter().position(|c| c.nome == nome) {
                self.outras_contas.push(antes.swap_remove(i));
                continue;
            }
            let Ok(pasta) = contas::pasta(&self.local.raiz, &nome) else {
                continue;
            };
            let sessao = Sessao::nova(pasta.join(contas::ARQUIVO_SOCKET));
            let escuta = acompanhar(nome.clone(), sessao, cx);
            self.outras_contas.push(OutraConta {
                nome,
                resumo: ResumoConta::default(),
                foto: None,
                parada: true,
                _escuta: escuta,
            });
        }
        cx.notify();
    }

    fn outra_conta(&mut self, nome: &str) -> Option<&mut OutraConta> {
        self.outras_contas.iter_mut().find(|c| c.nome == nome)
    }

    fn socket_da_conta(&self, nome: &str) -> Option<PathBuf> {
        let pasta = contas::pasta(&self.local.raiz, nome).ok()?;
        Some(pasta.join(contas::ARQUIVO_SOCKET))
    }

    /// Mostra a conta `nome` nesta janela, no lugar da atual. A conta que sai continua
    /// conectada e passa para a barra, com as outras.
    fn trocar_conta(&mut self, nome: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(socket) = self.socket_da_conta(nome) else {
            return;
        };
        let nome = nome.to_owned();
        cx.spawn_in(window, async move |this, cx| {
            let sessao = cx
                .background_spawn(async move { Sessao::abrir(socket) })
                .await;
            this.update_in(cx, |zap, window, cx| match sessao {
                Ok(sessao) => zap.mostrar_conta(Arc::new(sessao), window, cx),
                Err(erro) => zap.avisar(format!("A conta {nome} não respondeu: {erro}"), cx),
            })
            .ok();
        })
        .detach();
    }

    fn mostrar_conta(&mut self, sessao: Arc<Sessao>, window: &mut Window, cx: &mut Context<Self>) {
        // Para o serviço da conta que sai, a janela deixa de estar nela: as notificações dela
        // voltam a aparecer.
        self.focada = false;
        self.informar_foco(cx);
        // O que foi digitado espera a volta para a conta.
        self.guardar_rascunho(cx);
        let rascunhos = std::mem::take(&mut self.rascunhos);
        cx.default_global::<RascunhosDasContas>()
            .0
            .insert(self.local.nome.clone(), rascunhos);
        window.defer(cx, move |window, cx| {
            window.replace_root(cx, |window, cx| Zap::new(sessao, window, cx));
        });
    }

    /// Pergunta e cria mais uma conta, que aparece nesta janela na tela do QR code.
    fn pedir_conta_nova(&mut self, cx: &mut Context<Self>) {
        self.confirmar(
            "Adicionar outra conta?",
            "A janela passa para a conta nova, com o QR code para você ler no celular dela. As \
             contas que já estão aqui continuam conectadas e ficam na barra.",
            "Adicionar",
            false,
            |_, window, cx| {
                cx.spawn_in(window, async move |this, cx| {
                    let nome = cx
                        .background_spawn(async move { rodar(&["contas", "adicionar"]) })
                        .await;
                    this.update_in(cx, |zap, window, cx| match nome {
                        Ok(nome) => zap.trocar_conta(nome.trim(), window, cx),
                        Err(erro) => zap.avisar(erro, cx),
                    })
                    .ok();
                })
                .detach();
            },
            cx,
        );
    }

    fn pedir_remover_conta(&mut self, nome: String, cx: &mut Context<Self>) {
        self.confirmar(
            "Remover esta conta?",
            "Ela sai desta barra, e o que estiver guardado dela neste computador é apagado.",
            "Remover",
            true,
            move |zap, _, cx| {
                let nome = nome.clone();
                zap.rodar_zap(
                    cx,
                    move || rodar(&["contas", "remover", &nome]),
                    |zap, _, cx| zap.atualizar_contas(cx),
                );
            },
            cx,
        );
    }

    /// Roda `f`, que chama o comando `zap`, fora da interface; a falha vira aviso.
    fn rodar_zap<T: Send + 'static>(
        &self,
        cx: &mut Context<Self>,
        f: impl FnOnce() -> Result<T, String> + Send + 'static,
        depois: impl FnOnce(&mut Zap, T, &mut Context<Zap>) + 'static,
    ) {
        cx.spawn(async move |this, cx| {
            let resultado = cx.background_spawn(async move { f() }).await;
            this.update(cx, |zap, cx| match resultado {
                Ok(valor) => depois(zap, valor, cx),
                Err(erro) => zap.avisar(erro, cx),
            })
            .ok();
        })
        .detach();
    }

    fn menu_da_conta(&mut self, nome: &str, e: &MouseDownEvent, cx: &mut Context<Self>) {
        let falta_conectar = self
            .outra_conta(nome)
            .is_some_and(|c| c.resumo.falta_conectar);
        let (abrir, remover) = (nome.to_owned(), nome.to_owned());
        let mut itens = vec![
            ItemMenu::new("Mostrar a conta", move |z, w, cx| {
                z.trocar_conta(&abrir, w, cx)
            })
            .icone(Icone::Conversas),
        ];
        // A conta conectada se desconecta no celular: removê-la daqui perderia o histórico.
        if falta_conectar {
            itens.push(
                ItemMenu::new("Remover a conta", move |z, _, cx| {
                    z.pedir_remover_conta(remover.clone(), cx)
                })
                .icone(Icone::Apagar)
                .perigo(),
            );
        }
        self.menu = Some(Menu {
            posicao: e.position,
            itens,
            reacoes: None,
        });
        cx.notify();
    }

    /// O "+" e as outras contas, de cima para baixo.
    pub(crate) fn render_outras_contas(&self, cx: &mut Context<Self>) -> Vec<AnyElement> {
        let t = self.tema.clone();
        // Com um menu ou diálogo aberto, a dica ficaria por cima dele.
        let com_dica = self.menu.is_none() && self.dialogo.is_none();
        let adicionar = div()
            .id("nav-nova-conta")
            .size(px(28.))
            .rounded_full()
            .border_1()
            .border_dashed()
            .border_color(t.icone_navegacao)
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .hover(|d| d.bg(t.fundo_item_hover))
            .child(icone(Icone::Adicionar, px(18.), t.icone_navegacao))
            .when(com_dica, |d| d.tooltip(dica("Adicionar outra conta", &t)))
            .on_click(cx.listener(|z, _, _, cx| z.pedir_conta_nova(cx)))
            .into_any_element();
        let mut itens = vec![adicionar];
        for conta in &self.outras_contas {
            let rotulo = conta.resumo.rotulo(&conta.nome);
            let aviso = if conta.parada {
                format!("{rotulo} (serviço parado)")
            } else if conta.resumo.falta_conectar {
                format!("{rotulo} (falta conectar)")
            } else {
                rotulo.clone()
            };
            let (abrir, menu) = (conta.nome.clone(), conta.nome.clone());
            let n = conta.resumo.nao_lidas;
            itens.push(
                div()
                    .id(SharedString::from(format!("nav-conta-{}", conta.nome)))
                    .relative()
                    .cursor_pointer()
                    .child(
                        div()
                            .when(conta.parada || conta.resumo.falta_conectar, |d| {
                                d.opacity(0.5)
                            })
                            .child(avatar(&rotulo, conta.foto.clone(), px(28.), false, &t)),
                    )
                    .when(n > 0, |d| {
                        d.child(
                            div()
                                .absolute()
                                .top(px(-5.))
                                .right(px(-7.))
                                .min_w(px(16.))
                                .h(px(16.))
                                .px(px(4.))
                                .rounded_full()
                                .bg(t.fundo_selo)
                                .text_color(t.texto_selo)
                                .text_size(px(10.))
                                .font_weight(FontWeight::SEMIBOLD)
                                .flex()
                                .items_center()
                                .justify_center()
                                .child(n.to_string()),
                        )
                    })
                    .when(com_dica, |d| d.tooltip(dica(aviso, &t)))
                    .on_click(cx.listener(move |z, _, w, cx| z.trocar_conta(&abrir, w, cx)))
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |z, e, _, cx| z.menu_da_conta(&menu, e, cx)),
                    )
                    .into_any_element(),
            );
        }
        itens
    }
}

/// Os rascunhos de cada conta que saiu da janela, até ela voltar.
#[derive(Default)]
struct RascunhosDasContas(HashMap<String, HashMap<String, String>>);

impl Global for RascunhosDasContas {}

/// Os rascunhos que a conta deixou ao sair da janela; vazio na primeira vez.
pub(crate) fn retomar_rascunhos(conta: &str, cx: &mut App) -> HashMap<String, String> {
    cx.default_global::<RascunhosDasContas>()
        .0
        .remove(conta)
        .unwrap_or_default()
}

/// Escuta o serviço da conta e mantém o resumo dela em dia.
fn acompanhar(nome: String, sessao: Sessao, cx: &mut Context<Zap>) -> (Escuta, Task<()>) {
    let (tx, rx) = async_channel::unbounded::<Notificacao>();
    // A janela fechou ou a conta saiu: não há mais para quem escutar.
    let escuta = Escuta::iniciar(sessao.clone(), move |n| tx.send_blocking(n).is_ok());
    let tarefa = cx.spawn(async move |this, cx| {
        let mut eu = String::new();
        while let Ok(primeira) = rx.recv().await {
            cx.background_executor().timer(JUNTAR_EVENTOS).await;
            let mut pedida = None;
            let mut caiu = false;
            for notificacao in
                std::iter::once(primeira).chain(std::iter::from_fn(|| rx.try_recv().ok()))
            {
                caiu = match notificacao {
                    Notificacao::Desconectado(_) => true,
                    Notificacao::Conectado => false,
                    _ => caiu,
                };
                pedida = pedida.max(releitura(&notificacao, &eu));
            }
            let sessao = sessao.clone();
            let conta = eu.clone();
            let lido = cx
                .background_spawn(async move {
                    match pedida {
                        _ if caiu => None,
                        Some(Releitura::Tudo) => ResumoConta::ler(&sessao).ok().map(|resumo| {
                            let foto = foto(&sessao, &resumo.eu);
                            Leitura::Tudo(resumo, foto)
                        }),
                        Some(Releitura::NaoLidas) if !conta.is_empty() => {
                            nao_lidas(&sessao).ok().map(Leitura::NaoLidas)
                        }
                        _ => None,
                    }
                })
                .await;
            if let Some(Leitura::Tudo(resumo, _)) = &lido {
                eu.clone_from(&resumo.eu);
            }
            let vivo = this.update(cx, |zap, cx| {
                if let Some(conta) = zap.outra_conta(&nome) {
                    conta.receber(caiu, lido);
                    cx.notify();
                }
            });
            if vivo.is_err() {
                break;
            }
        }
    });
    (escuta, tarefa)
}

/// O que foi relido da conta.
enum Leitura {
    Tudo(ResumoConta, Option<Vec<u8>>),
    NaoLidas(usize),
}

impl OutraConta {
    fn receber(&mut self, caiu: bool, lido: Option<Leitura>) {
        match lido {
            Some(Leitura::Tudo(resumo, foto)) => {
                self.resumo = resumo;
                self.foto = foto.and_then(|bytes| {
                    let formato = formato_imagem(&bytes)?;
                    Some(Arc::new(Image::from_bytes(formato, bytes)))
                });
                self.parada = false;
            }
            Some(Leitura::NaoLidas(n)) => {
                self.resumo.nao_lidas = n;
                self.parada = false;
            }
            None => self.parada = self.parada || caiu,
        }
    }
}

/// O comando `zap` com os `argumentos`: a saída padrão, ou o texto do erro.
fn rodar(argumentos: &[&str]) -> Result<String, String> {
    let saida = comando().args(argumentos).output().map_err(sem_comando)?;
    if saida.status.success() {
        Ok(String::from_utf8_lossy(&saida.stdout).into_owned())
    } else {
        let erro = String::from_utf8_lossy(&saida.stderr);
        Err(erro.trim().trim_start_matches("erro: ").to_owned())
    }
}

fn comando() -> Command {
    let ao_lado = std::env::current_exe()
        .ok()
        .and_then(|exe| {
            exe.parent()
                .map(|pasta| pasta.join(format!("{COMANDO}{}", std::env::consts::EXE_SUFFIX)))
        })
        .filter(|caminho| caminho.is_file());
    crate::processo::comando(ao_lado.as_deref().unwrap_or(Path::new(COMANDO)))
}

fn sem_comando(erro: std::io::Error) -> String {
    format!("O comando zap não rodou: {erro}")
}
