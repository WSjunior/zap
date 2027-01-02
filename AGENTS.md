# zapPessoal

## Git
- A `main` só recebe código por PR com o CI verde, inclusive do dono: o GitHub recusa push direto. Trabalhe numa branch, abra o PR com `gh pr create`, espere o CI (`gh pr checks --watch`) e mescle. Não precisa de aprovação de outra pessoa.
- Push sempre: todo commit vai para a branch dele no `origin` logo em seguida, sem pedir permissão e sem acumular commits locais. Vale também para commits pedidos em outra tarefa (ex.: atualização do Hermes que mexe no plugin).
- Tag de versão (`v*`) só o dono do repositório cria, e o GitHub recusa a dos colaboradores: ela publica o release, que as instalações baixam sozinhas.

## Instalação
- A instalação que roda é a do release (`instalar.sh`), atualizada sozinha pelo `zap-atualizar.timer` em até um minuto depois de publicada: mudança no código chega pelo release (seção Release). Para testar antes, `make install` põe o build local em `~/.local` e reinicia os serviços que estão rodando; o release seguinte o substitui.
- O zap é genérico: o que é do Hermes (plugin, rotinas de RPG, prompts, configuração) fica no repositório dele, `../hermes-zappessoal`, que instala com o próprio `make install`. Aqui ficam só a API e as mensagens agendadas.
- Dado pessoal (nome, telefone, JID, grupo, caminho de máquina) vai no `~/.config/zap/config.toml`, nunca no código, nos testes nem na documentação: o repositório vai ser público.

## Release
- Subir versão: `version` do `[workspace.package]` no `Cargo.toml`, `cargo update -w --offline` (o `Cargo.lock` guarda a versão de cada crate), commit `Versão X.Y.Z` por PR; depois do merge, na `main` atualizada, tag anotada `git tag -a vX.Y.Z -m vX.Y.Z` e push só da tag.
- A tag dispara o `release.yml`, que recusa tag diferente da versão, compila no perfil `dist` e publica `zap-x86_64-linux.tar.gz`, `zap-x86_64-windows.zip`, `zap-instalador-windows.exe` (`instalador/zap.iss`) e os pacotes `zap_<versão>_<os>_<arch>` com o `checksums.txt` (tag com hífen sai como pré-release), com as notas de `.github/notas/vX.Y.Z.md` quando o arquivo existe (senão, geradas pelo GitHub). As dependências vêm do cache que o mesmo workflow grava na `main` (uma tag não lê o cache de outra): se elas mudaram, espere o Release da `main` terminar antes de criar a tag. O CI roda à parte e não segura o release: confira os dois com `gh run list`.
- Mudou o instalador do Windows ou o `instalar.ps1`: os dois instalam na mesma pasta e mantêm o mesmo `zap.arquivos`, o PATH, o `Run` e o atalho. Antes da tag, `gh workflow run release.yml --ref <branch>` gera o instalador nos artefatos da execução, para provar num Windows limpo.

## Testes
- Rust, sempre um crate e com filtro: `make test CRATE=<crate> FILTRO=<filtro>` ou `cargo nextest run -p <crate> <filtro>`. Sem `CRATE`, o `make test` falha.
- Mudança nas rotas `/agente/*` e `/conta`, no `/enviar`, no `/status` ou no `zap historico`: `cargo build --locked -p zap-servico --example decisao_integrada` aqui e depois `make test` no `../hermes-zappessoal` (com o `target/` frio, a compilação dentro do teste passa do prazo dele).
