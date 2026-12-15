# zapPessoal

## Git
- Push sempre: todo commit vai para o `origin` logo em seguida, sem pedir permissão e sem acumular commits locais. Vale também para commits pedidos em outra tarefa (ex.: atualização do Hermes que mexe no plugin).

## Instalação
- A instalação que roda é a do release (`instalar.sh`), com o aviso de versão nova do `zap-atualizar.timer`: mudança no código chega pelo release, com a tag `v<versão>` igual à versão do `Cargo.toml`. Para testar antes, `make install` põe o build local em `~/.local` e reinicia os serviços que estão rodando; o release seguinte o substitui.
- O zap é genérico: o que é do Hermes (plugin, rotinas de RPG, prompts, configuração) fica no repositório dele, `../hermes-zappessoal`, que instala com o próprio `make install`. Aqui ficam só a API e as mensagens agendadas.
- Dado pessoal (nome, telefone, JID, grupo, caminho de máquina) vai no `~/.config/zap/config.toml`, nunca no código, nos testes nem na documentação: o repositório vai ser público.

## Testes
- Rust, sempre um crate e com filtro: `make test CRATE=<crate> FILTRO=<filtro>` ou `cargo nextest run -p <crate> <filtro>`. Sem `CRATE`, o `make test` falha.
- Mudança nas rotas `/agente/*` e `/conta`, no `/enviar`, no `/status` ou no `zap historico`: `cargo build --locked -p zap-servico --example decisao_integrada` aqui e depois `make test` no `../hermes-zappessoal` (com o `target/` frio, a compilação dentro do teste passa do prazo dele).
