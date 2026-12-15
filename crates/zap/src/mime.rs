//! O tipo do arquivo do `zap avisar` e do `zap send --conta agentes`: a tabela própria pela
//! extensão, depois a tabela geral de extensões e, por fim, o conteúdo.

/// Os tipos que vão inteiros, com os parâmetros: o WhatsApp só toca `.ogg` declarado como opus;
/// sem o codec, o áudio chega sem tocar.
const TABELA: [(&str, &str); 14] = [
    (".mp4", "video/mp4"),
    (".mov", "video/quicktime"),
    (".webm", "video/webm"),
    (".3gp", "video/3gpp"),
    (".jpg", "image/jpeg"),
    (".jpeg", "image/jpeg"),
    (".png", "image/png"),
    (".webp", "image/webp"),
    (".mp3", "audio/mpeg"),
    (".ogg", "audio/ogg; codecs=opus"),
    (".opus", "audio/ogg; codecs=opus"),
    (".m4a", "audio/mp4"),
    (".wav", "audio/wav"),
    (".pdf", "application/pdf"),
];

/// Quanto do começo do arquivo a detecção olha.
const AMOSTRA: usize = 512;

/// O MIME do arquivo `nome` com o conteúdo `dados`. Fora da [`TABELA`], o tipo perde os
/// parâmetros (`; charset=utf-8`, por exemplo).
pub(crate) fn do_arquivo(nome: &str, dados: &[u8]) -> String {
    let extensao = extensao(nome);
    let minuscula = extensao.to_lowercase();
    if let Some((_, tipo)) = TABELA.iter().find(|(ext, _)| *ext == minuscula) {
        return (*tipo).to_owned();
    }
    let tipo = extensao
        .strip_prefix('.')
        .and_then(|ext| mime_guess::from_ext(ext).first_raw())
        .map_or_else(|| detectar(dados), str::to_owned);
    tipo.split(';').next().unwrap_or_default().trim().to_owned()
}

/// O tipo do pedido ao socket pelo MIME: `video`, `imagem`, `audio` ou `documento`.
pub(crate) fn tipo_de_envio(mime: &str) -> &'static str {
    if mime.starts_with("video/") {
        "video"
    } else if mime.starts_with("image/") {
        "imagem"
    } else if mime.starts_with("audio/") {
        "audio"
    } else {
        "documento"
    }
}

/// A extensão com o ponto, do último ponto do nome em diante; vazia sem ponto.
fn extensao(nome: &str) -> &str {
    nome.rfind('.').map_or("", |i| &nome[i..])
}

/// O tipo pelo conteúdo: a assinatura do formato; sem ela, texto quando o começo não tem byte de
/// controle binário, e `application/octet-stream` no resto.
fn detectar(dados: &[u8]) -> String {
    if let Some(tipo) = infer::get(dados) {
        return tipo.mime_type().to_owned();
    }
    let amostra = &dados[..dados.len().min(AMOSTRA)];
    let binario = amostra
        .iter()
        .any(|&b| matches!(b, 0x00..=0x08 | 0x0B | 0x0E..=0x1A | 0x1C..=0x1F));
    if binario {
        "application/octet-stream".to_owned()
    } else {
        "text/plain".to_owned()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn tabela_propria_vence_e_ogg_leva_o_codec() {
        assert_eq!(do_arquivo("aviso.OGG", b"x"), "audio/ogg; codecs=opus");
        assert_eq!(do_arquivo("demo.mp4", b"x"), "video/mp4");
    }

    #[test]
    fn fora_da_tabela_usa_a_extensao_e_depois_o_conteudo() {
        assert_eq!(do_arquivo("notas.txt", b"oi"), "text/plain");
        let png = [
            0x89, b'P', b'N', b'G', 0x0D, 0x0A, 0x1A, 0x0A, 0, 0, 0, 0x0D,
        ];
        assert_eq!(do_arquivo("sem-extensao", &png), "image/png");
        assert_eq!(do_arquivo("sem-extensao", b"texto puro"), "text/plain");
        assert_eq!(
            do_arquivo("sem-extensao", &[0, 1, 2]),
            "application/octet-stream"
        );
    }

    #[test]
    fn tipo_do_envio_pelo_prefixo_do_mime() {
        assert_eq!(tipo_de_envio("video/quicktime"), "video");
        assert_eq!(tipo_de_envio("image/webp"), "imagem");
        assert_eq!(tipo_de_envio("audio/ogg; codecs=opus"), "audio");
        assert_eq!(tipo_de_envio("application/pdf"), "documento");
    }
}
