//! Prévia de link: o domínio que aparece no cartão e o que é vídeo do YouTube.

/// O domínio do endereço, sem o `www.`.
pub(crate) fn dominio(url: &str) -> &str {
    let endereco = sem_esquema(url);
    let fim = endereco.find(['/', '?', '#']).unwrap_or(endereco.len());
    &endereco[..fim]
}

/// O endereço sem `https://` nem `www.`.
fn sem_esquema(url: &str) -> &str {
    let endereco = url.split_once("://").map_or(url, |(_, resto)| resto);
    endereco.strip_prefix("www.").unwrap_or(endereco)
}

/// O endereço abre um vídeo do YouTube (o cartão ganha o botão de tocar e a marca).
pub(crate) fn video_do_youtube(url: &str) -> bool {
    let endereco = sem_esquema(url);
    let endereco = endereco.strip_prefix("m.").unwrap_or(endereco);
    [
        "youtu.be/",
        "youtube.com/watch?",
        "youtube.com/shorts/",
        "youtube.com/live/",
    ]
    .iter()
    .any(|inicio| endereco.len() > inicio.len() && endereco.starts_with(inicio))
}

#[cfg(test)]
mod testes {
    use super::*;

    #[test]
    fn dominio_sai_sem_www_e_sem_caminho() {
        assert_eq!(
            dominio("https://www.youtube.com/watch?v=aqz-KE-bpKQ"),
            "youtube.com"
        );
        assert_eq!(dominio("http://docs.tilt.dev"), "docs.tilt.dev");
        assert_eq!(dominio("github.com/x"), "github.com");
        assert_eq!(dominio("https://exemplo.com?a=1"), "exemplo.com");
    }

    #[test]
    fn youtube_e_o_endereco_de_um_video() {
        for url in [
            "https://www.youtube.com/watch?v=aqz-KE-bpKQ",
            "https://m.youtube.com/watch?v=aqz",
            "https://youtu.be/K3ln7IHcopM?is=x",
            "https://youtube.com/shorts/abc",
            "https://www.youtube.com/live/abc",
        ] {
            assert!(video_do_youtube(url), "{url}");
        }
        for url in [
            "https://www.youtube.com/",
            "https://www.youtube.com/@canal",
            "https://youtu.be/",
            "https://naoyoutube.com/watch?v=x",
            "https://exemplo.com/youtu.be/x",
        ] {
            assert!(!video_do_youtube(url), "{url}");
        }
    }
}
