//! Ligações de voz e de vídeo: o estado da chamada (evento `chamada` e `GET /status`), os corpos
//! das rotas `/chamadas/*` do socket e os quadros do WebSocket `/chamadas/video`.

use serde::{Deserialize, Serialize};

use crate::mensagens::ItemTranscricao;
use crate::omitir;

/// A chamada da conta: a que está em andamento ou a que acabou de acabar (`estado` "encerrada").
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct EstadoChamada {
    /// "tocando" (recebida, esperando atender), "chamando" (feita, esperando o outro lado),
    /// "em_chamada" ou "encerrada".
    pub estado: String,
    pub id: String,
    /// A conversa direta com a outra ponta.
    pub com: String,
    /// Esta conta ligou.
    #[serde(skip_serializing_if = "omitir::falso")]
    pub de_mim: bool,
    /// Quando o áudio conectou, em segundos Unix; zero antes disso.
    #[serde(skip_serializing_if = "omitir::zero")]
    pub conectada_em: i64,
    #[serde(skip_serializing_if = "omitir::falso")]
    pub mudo: bool,
    /// Chamada de vídeo: a oferta veio com vídeo, esta conta ligou com vídeo ou ela passou a vídeo.
    #[serde(skip_serializing_if = "omitir::falso")]
    pub video: bool,
    /// A câmera desta conta está ligada.
    #[serde(skip_serializing_if = "omitir::falso")]
    pub camera: bool,
    /// A câmera do outro lado está ligada.
    #[serde(skip_serializing_if = "omitir::falso")]
    pub camera_do_outro: bool,
    /// O outro lado pediu para passar a chamada de voz a vídeo e espera a resposta.
    #[serde(skip_serializing_if = "omitir::falso")]
    pub pedido_de_video: bool,
}

/// `{id}`: corpo de `POST /chamadas/recusar` e resposta de `POST /chamadas/ligar`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CorpoChamada {
    pub id: String,
}

/// `{id, camera}`: corpo de `POST /chamadas/atender`. Numa chamada de vídeo, `camera` atende com a
/// câmera ligada; sem ela, o vídeo do outro lado chega do mesmo jeito.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CorpoAtender {
    pub id: String,
    #[serde(skip_serializing_if = "omitir::falso")]
    pub camera: bool,
}

/// `{ligada}`: corpo de `POST /chamadas/camera`, que liga ou desliga a câmera desta conta.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CorpoCamera {
    pub ligada: bool,
}

/// `{mudo}`: corpo de `POST /chamadas/mudo`.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CorpoMudo {
    pub mudo: bool,
}

/// `{para, video}`: corpo de `POST /chamadas/ligar`, com o JID da conversa direta; `video` liga já
/// com a câmera.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct CorpoLigar {
    pub para: String,
    #[serde(skip_serializing_if = "omitir::falso")]
    pub video: bool,
}

/// Aviso em texto no WebSocket `/chamadas/video`: do serviço à janela, `{"quadroChave": true}`
/// pede um quadro-chave à câmera; da janela ao serviço, `{"pedirQuadroChave": true}` pede um ao
/// outro lado (o decodificador perdeu um quadro).
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default, rename_all = "camelCase")]
pub struct AvisoVideo {
    #[serde(skip_serializing_if = "omitir::falso")]
    pub quadro_chave: bool,
    #[serde(skip_serializing_if = "omitir::falso")]
    pub pedir_quadro_chave: bool,
}

/// Quadros por segundo da câmera que a janela manda pelo WebSocket `/chamadas/video`.
pub const QUADROS_POR_SEGUNDO: u32 = 20;

/// Um quadro da câmera em binário no WebSocket `/chamadas/video`, da janela ao serviço: o tempo
/// de captura (90 kHz) em 4 bytes big-endian e a access unit H.264 Annex-B.
#[must_use]
pub fn embrulhar_camera(tempo: u32, dados: &[u8]) -> Vec<u8> {
    let mut quadro = Vec::with_capacity(4 + dados.len());
    quadro.extend_from_slice(&tempo.to_be_bytes());
    quadro.extend_from_slice(dados);
    quadro
}

/// O tempo e a access unit de um quadro da câmera; `None` quando ele não tem nem o tempo.
#[must_use]
pub fn desembrulhar_camera(quadro: &[u8]) -> Option<(u32, &[u8])> {
    let (tempo, dados) = quadro.split_first_chunk::<4>()?;
    Some((u32::from_be_bytes(*tempo), dados))
}

/// Um quadro do outro lado em binário no WebSocket `/chamadas/video`, do serviço à janela: um byte
/// com o quadro-chave no bit 0 e a orientação (quartos de volta) nos bits 1 e 2, e a access unit.
#[must_use]
pub fn embrulhar_recebido(chave: bool, orientacao: u8, dados: &[u8]) -> Vec<u8> {
    let mut quadro = Vec::with_capacity(1 + dados.len());
    quadro.push(u8::from(chave) | ((orientacao & 3) << 1));
    quadro.extend_from_slice(dados);
    quadro
}

/// Quadro-chave, orientação e access unit de um quadro do outro lado; `None` quando vazio.
#[must_use]
pub fn desembrulhar_recebido(quadro: &[u8]) -> Option<(bool, u8, &[u8])> {
    let (marca, dados) = quadro.split_first()?;
    Some((marca & 1 == 1, (marca >> 1) & 3, dados))
}

/// `{itens}`: resposta de `GET /chamadas/transcricao?id=`, as falas na ordem.
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(default)]
pub struct TranscricaoChamada {
    pub itens: Vec<ItemTranscricao>,
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn quadro_da_camera_leva_o_tempo_e_a_access_unit() {
        let quadro = embrulhar_camera(0x0102_0304, &[0, 0, 0, 1, 0x65]);
        assert_eq!(&quadro[..4], &[1, 2, 3, 4]);
        assert_eq!(
            desembrulhar_camera(&quadro),
            Some((0x0102_0304, &[0, 0, 0, 1, 0x65][..]))
        );
        assert_eq!(desembrulhar_camera(&[1, 2, 3]), None);
    }

    #[test]
    fn quadro_recebido_leva_chave_e_orientacao_no_primeiro_byte() {
        let quadro = embrulhar_recebido(true, 3, &[0, 0, 0, 1, 0x67]);
        assert_eq!(quadro[0], 0b111);
        assert_eq!(
            desembrulhar_recebido(&quadro),
            Some((true, 3, &[0, 0, 0, 1, 0x67][..]))
        );
        assert_eq!(
            desembrulhar_recebido(&embrulhar_recebido(false, 2, &[9])),
            Some((false, 2, &[9][..]))
        );
        assert_eq!(desembrulhar_recebido(&[]), None);
    }
}
