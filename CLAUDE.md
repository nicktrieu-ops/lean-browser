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

# Using fewer tokens

- Replies (after [Caveman](https://github.com/JuliusBrussee/caveman)): answer first, in short plain sentences. No greeting, recap or offer to help. Keep every "not" and "only", and every number, path and error, exact. Write warnings, questions, code comments and pull requests in full.
- New code (after [Ponytail](https://github.com/DietrichGebert/ponytail)): use what is already in this repository, then the standard library, then a dependency it already has. Add no option or layer that nobody asked for. Never cut error handling, security, accessibility or tests.
- Command output (after [token-saviour](https://github.com/vagkaratzas/token-saviour)): use quiet flags such as `cargo test -q`, and `tail` or `grep` long logs. If something fails, look at the full error.
- Long threads (handoff): when a piece of work ends and unrelated work follows, suggest a new thread, with a short summary to start it: the goal, what is done, decisions, the next step, and links instead of copies.
