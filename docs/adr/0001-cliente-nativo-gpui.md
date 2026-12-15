# 0001: Interface em Rust com GPUI, falando com o `zap serve` pela API HTTP

Data: 13/12/2026. Situação: aceita; substituída em parte pelo 0002 (página web e transporte).

## Contexto

A interface do zap é uma página (HTML, CSS e JavaScript em `internal/web/pagina`)
servida pelo `zap serve` em `127.0.0.1:47430`, que o `zap tray` abre no Chrome em
modo `--app`. A janela depende de um navegador instalado e o visual fica preso às
limitações da página. O pedido é ter um cliente desktop nativo em Rust com GPUI que
copie o WhatsApp Web com o máximo de recursos que o whatsmeow entrega, mantendo o
backend em Go.

## Alternativas

1. Cliente GPUI consumindo a API HTTP e os eventos (SSE) que o `zap serve` já publica.
2. Cliente GPUI falando com o processo Go por um socket Unix próprio, com protocolo novo.
3. Biblioteca Go embutida no binário Rust (cgo e FFI).

## Decisão

Alternativa 1. A API já cobre conversas, mensagens, mídia, grupos, busca, agendamentos
e eventos em tempo real, e é a mesma que a página usa: os dois clientes convivem
durante a migração sem duplicar regra de negócio. O que o WhatsApp Web tem e a API
não expõe entra como rota nova no Go, usada pelos dois clientes.

- O cliente fica em `crates/zap-cliente/` (crate Rust) neste repositório (até o 0002, em `cliente/`).
- A entrada usa o mesmo mecanismo do `zap tray`: token de uso único pelo socket Unix,
  trocado pelo cookie de sessão em `GET /entrar`.
- O `zap tray` (ícone, contador e notificações) continua em Go e passa a abrir o
  cliente nativo em vez do Chrome.
- A página web continua servida até o cliente nativo cobrir o que ela faz; a remoção
  dela é decisão separada.
- O clone segue o visual e o comportamento do WhatsApp Web levantados com o REA
  (fontes, cores e medidas do próprio WhatsApp Web, temas claro e escuro). Recursos
  próprios do zap (agendadas, modo anônimo, conta dos agentes, automação, busca no
  histórico inteiro) continuam, nas configurações e menus onde já estão.

## Consequências

- Dois clientes da mesma API enquanto a página existir: mudança de contrato atualiza
  os dois.
- O cliente nativo não tem acesso direto ao SQLite nem ao whatsmeow; tudo passa pela
  API, que continua sendo a fronteira testada.
- Chamadas de voz e vídeo ficam fora: o whatsmeow só avisa e recusa.
