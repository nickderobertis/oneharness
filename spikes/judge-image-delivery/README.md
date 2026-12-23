# Judge image-delivery spike

Measures what a judge's model actually receives when handed several images, on Codex and
Claude Code, and runs the naming trial on each delivery path. Kept on this spike branch only;
nothing here lands.

- `fixtures.py`: synthetic fixture generator (8 PNGs with boxed marker words at top, middle
  and bottom; a doc referencing them 24 times, 4 files reused; a `long` set of 1280 px wide
  pages 4200 to 16000 px tall). Fixed seeds, no real content.
- `proxy.py`: capturing proxy at the harness's provider base URL. `capture.py` decodes what it
  captured: each image's pixels, bytes, position and adjacent text.
- `measure.py` / `measure.sh`: one measurement per invocation:

      ./measure.sh trial  --harness {codex,claude-code} --path {judge,judge-real,image,labelled,band} \
                          [--fixture-set {standard,long}] --reps 5 --out FILE
      ./measure.sh limits --harness {codex,claude-code} --kind {attach,attach-original,tool} \
                          --probe {size,count} [--count N] [--sizes WxH,...] --out FILE
      ./measure.sh summarize results/trials/*.json

  Needs `oneagentgraph`/`oneharness` at ai-orchestrator's pins in `$SPIKE_ORCHESTRATOR_ROOT/.venv/bin`,
  oneharness `main` at `target/release/oneharness`, and the host's
  `ORCHESTRATOR_CODEX_ALT_HOME` / `ORCHESTRATOR_CLAUDE_ALT3_CONFIG_DIR` identities.
- `results/`: every run the report cites (`trials/`, `limits/`, and `summary.json`, which is
  `summarize` over `trials/`).
