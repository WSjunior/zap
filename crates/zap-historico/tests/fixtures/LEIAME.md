# Fixtures do `zap-historico`

Banco de exemplo no formato v12, em claro, com dados fictícios. Os arquivos são fixos e não há
gerador: servem para conferir a abertura e a conversão de um banco antigo para o cifrado.

| Arquivo | Conteúdo | Uso no plano |
|---|---|---|
| `historico-v12-claro.db` | Banco v12 em claro (`user_version` 12, `journal_mode=DELETE`, sem `-wal`), com conversas direta, grupo, comunidade (com avisos e grupo ligado), canal e status; contatos e push name por `@lid`; mensagens de texto, citação, imagem, documento e voz (com `bruto`), cartão de contato, enquete, editada, apagada e favorita; reações, votos, recibos; agendamentos único e semanal nas duas contas; envios; fila do Hermes (`hermes_entradas` pendente, concluída e com falha; `hermes_respostas` enviada e incerta) e chaves de `meta` (inclusive `appstate_ressincronizado` = "2") | Tarefas 3.1 e 3.2: consultas e conversão para cifrado com as mesmas contagens |
| `historico-v12-claro.contagens.json` | Contagem de linhas por tabela do banco acima (inclusive as tabelas internas do FTS5) | Tarefa 3.2: conferência depois da conversão |

O `hermes_respostas.criada_em` tem um horário fixo, não o relógio real da gravação.
