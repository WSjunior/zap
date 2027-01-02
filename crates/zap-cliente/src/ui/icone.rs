//! Ícones SVG embutidos (ver `assets.rs`). O GPUI pinta o SVG como máscara, na cor do texto.

use gpui::{Hsla, Pixels, Svg, prelude::*, svg};

macro_rules! icones {
    ($($nome:ident => $arquivo:literal,)*) => {
        /// Ícone da interface; o arquivo é o Material Symbols Rounded de mesmo nome (`ms-*`) ou um
        /// desenho do cliente (`zp-*`).
        /// É o catálogo dos SVGs embutidos: alguns ficam reservados para telas ainda não feitas.
        #[allow(dead_code)]
        #[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
        pub(crate) enum Icone { $($nome,)* }

        impl Icone {
            pub(crate) fn caminho(self) -> &'static str {
                match self { $(Icone::$nome => concat!("icones/", $arquivo, ".svg"),)* }
            }

            #[cfg(test)]
            pub(crate) fn todos() -> Vec<Icone> {
                vec![$(Icone::$nome,)*]
            }
        }
    };
}

icones! {
    Conversas => "zp-conversa-cheia",
    ConversasContorno => "zp-conversa",
    Ligacoes => "ms-call",
    Status => "zp-status",
    StatusCheio => "zp-status-cheio",
    Canais => "zp-canais",
    CanaisCheio => "zp-canais-cheio",
    Comunidades => "zp-comunidades",
    ComunidadesCheio => "zp-comunidades-cheia",
    Midia => "ms-perm_media",
    Configuracoes => "ms-settings",
    NovaConversa => "zp-conversa-nova",
    MaisOpcoes => "zp-mais-vertical",
    MaisHorizontal => "zp-mais-horizontal",
    Pesquisar => "ms-search",
    Voltar => "ms-arrow_back",
    Fechar => "ms-close",
    Adicionar => "ms-add",
    Arquivar => "ms-archive",
    Desarquivar => "ms-unarchive",
    Fixada => "ms-keep",
    Desafixar => "ms-keep_off",
    Silenciada => "ms-notifications_off",
    Notificacoes => "ms-notifications",
    Expandir => "ms-keyboard_arrow_down",
    ChevronDireita => "ms-chevron_right",
    ChevronEsquerda => "ms-chevron_left",
    Mencao => "ms-alternate_email",
    Bloquear => "ms-block",
    Entregue => "zp-tique-duplo",
    Lida => "zp-tique-duplo",
    Enviada => "ms-check",
    Pendente => "ms-schedule",
    Relogio => "ms-schedule",
    CaudaEntrada => "zp-cauda-entrada",
    CaudaSaida => "zp-cauda-saida",
    Anexar => "ms-attach_file",
    Emoji => "zp-figurinha-rosto",
    Humor => "ms-mood",
    Microfone => "ms-mic",
    MicrofoneCheio => "ms-mic-fill",
    VozCheio => "ms-mic-fill",
    Enviar => "ms-send-fill",
    Encaminhar => "ms-forward",
    EncaminharMenu => "ms-forward",
    Responder => "ms-reply",
    ResponderParticular => "zp-responder-particular",
    Copiar => "ms-content_copy",
    Apagar => "ms-delete",
    Editar => "ms-edit",
    Estrela => "ms-star-fill",
    EstrelaContorno => "ms-star",
    SemEstrela => "zp-estrela-riscada",
    Info => "ms-info",
    Tocar => "ms-play_arrow-fill",
    Pausar => "ms-pause-fill",
    Video => "ms-videocam",
    VideoCheio => "ms-videocam-fill",
    LigacaoVideo => "ms-video_call",
    Imagem => "ms-image",
    Camera => "ms-photo_camera",
    CameraCheio => "ms-photo_camera-fill",
    Documento => "ms-description",
    DocumentoCheio => "ms-description-fill",
    Fones => "ms-headphones-fill",
    Contato => "ms-person-fill",
    AdicionarPessoa => "ms-person_add",
    RemoverPessoa => "ms-person_remove",
    Promover => "ms-add_moderator",
    Rebaixar => "ms-remove_moderator",
    Grupo => "ms-group",
    GrupoCheio => "ms-group-fill",
    NovoGrupo => "ms-group_add",
    Enquete => "zp-enquete",
    Figurinha => "zp-figurinha",
    Gif => "ms-gif_2",
    Localizacao => "ms-location_on",
    Link => "ms-link",
    Baixar => "ms-download",
    AbrirFora => "ms-open_in_new",
    Cadeado => "ms-lock",
    Temporarias => "zp-temporarias",
    NaoSuportada => "zp-conversa-erro",
    MarcarLida => "ms-mark_chat_read",
    MarcarNaoLida => "ms-mark_chat_unread",
    ZoomMais => "ms-zoom_in",
    ZoomMenos => "ms-zoom_out",
    Sair => "ms-logout",
    Chave => "ms-key",
    Teclado => "ms-keyboard",
    Paleta => "ms-palette",
    Ajuda => "ms-help",
    Seguranca => "ms-security",
    Conta => "ms-account_circle",
    Filtro => "ms-filter",
    Ordenar => "ms-sort",
    Megafone => "ms-campaign-fill",
    Evento => "ms-event",
    Pasta => "ms-folder",
    ConfirmarCirculo => "ms-check_circle",
    Confirmar => "ms-check",
    CaixaMarcada => "ms-check_box",
    Cancelar => "ms-cancel",
    Agenda => "ms-schedule",
    Visualizar => "ms-visibility",
    Disco => "ms-sticky_note_2",
    AdicionarFoto => "ms-add_a_photo",
    Lista => "ms-format_list_bulleted",
    GiradorTrilho => "zp-girador-trilho",
    GiradorArco => "zp-girador-arco",
    GiradorBaixa => "zp-girador-baixa",
    Hd => "ms-hd-fill",
    FolhaLisa => "ms-draft-fill",
    FolhaDobra => "zp-folha-dobra",
    MarcaLinhas => "zp-folha-linhas",
    MarcaTabela => "zp-folha-tabela",
    MarcaApresentacao => "zp-folha-apresentacao",
    Verificado => "ms-verified-fill",
    LigacaoFeita => "ms-phone_forwarded-fill",
    LigacaoRecebida => "ms-phone_callback-fill",
    Ligacao => "ms-call-fill",
    Desligar => "ms-call_end-fill",
    LigacaoContorno => "ms-call",
    CameraDesligada => "ms-videocam_off-fill",
    LigacaoVideoFeita => "zp-ligacao-video-feita",
    LigacaoVideoRecebida => "zp-ligacao-video-recebida",
    SetaBaixo => "ms-arrow_drop_down",
    MicrofoneMudo => "ms-mic_off-fill",
    AdicionarStatus => "zp-status-adicionar",
    Erro => "ms-error",
    ImagemQuebrada => "ms-broken_image",
    Robo => "ms-science",
    Trocar => "ms-switch_account",
    CategoriaNatureza => "ms-emoji_nature",
    CategoriaComida => "ms-emoji_food_beverage",
    CategoriaAtividade => "ms-sports_basketball",
    CategoriaViagem => "ms-directions_car",
    CategoriaObjetos => "ms-emoji_objects",
    CategoriaSimbolos => "ms-emoji_symbols",
    CategoriaBandeiras => "ms-flag",
    Som => "ms-volume_up",
    SemSom => "ms-volume_off",
    TelaCheia => "ms-fullscreen",
    Youtube => "ms-smart_display-fill",
}

/// Ícone quadrado de `tamanho`, na `cor`.
pub(crate) fn icone(i: Icone, tamanho: Pixels, cor: Hsla) -> Svg {
    svg()
        .path(i.caminho())
        .size(tamanho)
        .flex_none()
        .text_color(cor)
}
