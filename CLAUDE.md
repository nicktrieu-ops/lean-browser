# Finding code

`tools/graph` looks things up in a graph of this repository, which costs far
fewer tokens than reading whole files. It keeps the graph up to date itself.

- `tools/graph outline FILE`: what is in a file, with line numbers. Use it before reading a file of more than about 200 lines, then read only the lines you need.
- `tools/graph def NAME`: where something is defined.
- `tools/graph callers NAME` and `callees NAME`: what calls it, and what it calls. If a name is ambiguous, use `FILE:NAME`.
- `tools/graph tests NAME`: the tests that use it.

A very common name such as `connect` makes `callers` list every text match.

For plain text, such as a message or a setting, `grep` is cheaper. Skip
`graphify query`, which often prints about 2,000 tokens of loosely related names.
Don't run `graphify install`: its skill file alone is about 13,000 tokens.
