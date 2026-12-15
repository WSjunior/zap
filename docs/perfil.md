# Foto própria da conta de agente

API de operador local, só no socket Unix 0600 de uma conta de agente (`contas/<nome>/zap.sock`). A conta principal e as contas comuns respondem 404, e o agente não a usa. Não recebe JID, grupo nem caminho de arquivo do cliente.

```sh
# Consulta diretamente o WhatsApp e baixa a foto, sem cache local (404 se ausente).
curl --fail --unix-socket ~/.local/share/zap/contas/<nome>/zap.sock \
  -D foto.headers -o foto.jpg http://zap/perfil/foto

# Alteração explicitamente autorizada; sem envio de mensagens.
curl --fail-with-body --unix-socket ~/.local/share/zap/contas/<nome>/zap.sock \
  -X PUT --data-binary @foto.jpg http://zap/perfil/foto
```

Entrada: JPEG quadrado de 96 a 640 pixels e até 2 MiB. Antes de alterar, consulta a foto remota e, se existir, baixa uma cópia em `~/.local/share/zap/contas/<nome>/perfil-backups/previous-*.jpg` (arquivo 0600, diretório 0700). Falha no backup bloqueia a alteração. Resposta JSON inclui `id`, `verificado` e `backup` (string vazia quando a foto anterior não existia).

Depois da aceitação, faz outra consulta remota e exige o mesmo ID; falha/timeout implica resultado incerto e **não autoriza repetição automática**. O operador deve fazer GET e conferir antes de repetir. Para validação visual exata, baixe o GET e compare pixels decodificados com a origem; metadados JPEG podem mudar sem mudar pixels.

## Protocolo

O WhatsApp não tem uma operação própria de "trocar a minha foto": a troca usa o mesmo IQ `w:profile:picture` da foto de grupo, sem o atributo `target`, o que vale para a própria conta. É o que faz o Baileys em `src/Socket/chats.ts`, função `updateProfilePicture`, que para o JID próprio deixa `targetJid` indefinido (https://github.com/WhiskeySockets/Baileys/blob/master/src/Socket/chats.ts). Não é API oficial da Meta; é o protocolo dos aparelhos conectados, conferido no servidor real.

Testes: `cargo nextest run -p zap-servico perfil` (o módulo `acoes::perfil` e a rota no socket). A suíte inclui backup anterior, ausência de foto, atualização sem target, rejeição do servidor, divergência do ID remoto, dados inválidos e roteamento Unix. Não envia testes para grupos.
