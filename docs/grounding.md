# Grounded code facts on a local model

Use this [Rust example](../crates/litho-generator/examples/grounding.rs) to compare
small, source-backed facts before running [full generation](../README.md).
It exercises the local chat server directly. It does not measure retrieval,
Codex agent turns, long-form prose or generated files.

## Reproduce the comparison

Use a trusted local [llama-server](https://github.com/ggml-org/llama.cpp/blob/master/tools/server/README.md)
build with grammar and JSON schema support. Record the GGUF SHA-256, server build,
driver, observed device, layer placement and free memory. The alias alone
cannot identify the weights. Use an idle GPU that fits the weights and KV cache.
The example does not pull weights, read repository contents or send credentials.

```sh
cargo test --locked -p litho-generator --example grounding
llama-server -m model.gguf -a litho-local --host 127.0.0.1 --port 18532 --no-webui --no-slots --no-agent -ngl 99 --fit off -c 4096 -np 1 --reasoning off --temp 0 --seed 42
```

After the server is ready, confirm the loopback listener belongs to that process.
In a second terminal run the following and save each model to a fresh file.

```sh
cargo run --locked -p litho-generator --example grounding -- 18532 4 > scores.jsonl
```

Stop the server after the last run. Use a multiple of four rounds so each
approach takes first position equally often. Version 3 emits 24 JSON lines per
round. Use only complete runs and check the exit status. HTTP errors count as
failures, with a nonzero final exit. A connection failure or timeout stops
further requests. The remaining rows record skipped failures so a dead service
cannot produce a partial success rate. A valid HTTP response with a bad answer
counts as a scored failure. Check `score.pass` even on exit zero.
Each request uses temperature zero, seed 42 plus the round, a 64-token limit
and prompt caching disabled. Check `timings.cache_n` or server logs.

## Read the results

The six synthetic cases in `cases()` cover an opaque signature, last-unit dispatch,
a changed guard, a negated call across files, an instruction embedded in a comment
and a distractor with missing evidence. Labels are balanced across true, false
and unknown. Each case names the single line to cite in the test oracle.
Only the source and question go to the model.

- Plain prompts request JSON. A fence or a Boolean in place of a string fails.
- Schema adds a response schema. Bounded uses a [grammar](https://github.com/ggml-org/llama.cpp/blob/master/grammars/README.md)
  with full source locations. Both keep the plain prompt.
- Compact asks for a label and a numbered row. Rust expands the row against
  that request's evidence. This changes both instructions and allowed outputs.

Report valid shape, correct label, exact supporting location and joint success
separately. The last three require valid shape and an untruncated answer.
Wrong citations in well-formed JSON still fail joint success. Use all attempts
as the denominator. Record client median and nearest-rank p95 in milliseconds,
completion tokens and server timings by mode. Separate cold startup. Repeat
under comparable load before inferring a hardware speedup.

[ALCE](https://arxiv.org/abs/2305.14627) motivates evaluating citation support
separately from answer correctness. [CodeXGLUE](https://arxiv.org/abs/2102.04664)
includes code understanding and summarization. These are local regression
fixtures, not scores on either published benchmark. Repeated greedy answers
measure stability on six cases. They do not increase the number of unique tasks.
Use a held-out project and review prose for omissions, fabricated reasoning,
untrusted instructions and unsupported claims before changing a default.

## Local observations

With llama.cpp b13876, one CUDA slot, RTX 2000 Ada Laptop and four rounds,
the table shows joint passes out of 24 and client median / p95 milliseconds.
The two model runs were sequential on a shared machine. Both models used the same inference and scoring code. The offline failure
policy was tightened after the measurements. Do not extrapolate these short responses
to full documents.

| Mode | Gemma 4 E2B Q4_K_M | Qwen 2.5 Coder 3B |
| --- | --- | --- |
| Plain | 0 · 520.5 / 581 | 8 · 375.5 / 408 |
| Schema | 24 · 638.5 / 782 | 8 · 383.5 / 396 |
| Compact | 16 · 180 / 368 | 4 · 146.5 / 213 |
| Bounded | 24 · 662 / 758 | 8 · 344 / 381 |

Gemma's plain answers used fenced JSON. Bounded cut average completion
tokens from 31.2 to 18.5 versus schema, with similar elapsed time. Compact
lost a branch citation and followed the misleading comment. Prefer schema
for this small fact check. A schema cannot guarantee that a statement is true.
Keep deterministic path and line checks outside the model.

For larger trials, prune irrelevant context on CPU, preserve exact line numbers
and keep a warm server. Check [device placement](https://github.com/ggml-org/llama.cpp/blob/master/docs/multi-gpu.md)
before testing parallel workers. Try isolated embedding or reranking workloads
on an iGPU or NPU only with a compatible backend, measured memory headroom
and a separate accuracy control. Do not count CPU fallback as accelerator use.
