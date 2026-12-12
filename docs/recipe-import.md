# Recipe app: LLM for recipe import

Dec 9, 2026 · @Christian

## Import pipeline

The LLM handles only two narrow steps of recipe import, so a small model is enough. Everything else is plain Rust.

1. **Read the recipe page in Rust.** Most Swedish recipe sites embed the recipe as schema.org structured data, which gives the ingredient list, servings and steps without an LLM.
2. **LLM: turn each ingredient line into structured data.** For example, "1 burk krossade tomater" becomes `{name: "krossade tomater", qty: 1, unit: "burk", grams: 400}`.
3. **Search the food database in Rust.** SQLite full-text search (FTS5) against the local Livsmedelsverket copy returns the 5 closest foods.
4. **LLM: pick the best of those 5.** Choosing from a short list is much easier for a small model than matching against the whole database.
5. **Remember every match** in a mapping table. Next time the same line comes up, no LLM call is needed.

The model name and Ollama address are configuration settings, so moving from cloud to the EliteDesk or a Mac Mini needs no code changes.

## Practical points

- **Validate JSON in Rust from day one.** Ollama's cloud models can't enforce a JSON schema yet ([Ollama docs](https://docs.ollama.com/cloud)). Parse each reply with serde, check it and retry on errors. With a local model, also use Ollama's `format` parameter, which forces output to match the schema.
- **Turn off thinking mode** for these calls. It is slower and adds nothing for simple extraction.
- **Don't hard-code one cloud model.** Ollama retires older cloud models as newer ones arrive ([model lifecycle](https://docs.ollama.com/cloud/model-lifecycle.md)), so keep a fallback model in the config.

## Model suggestions

Start with `gemma4:cloud`, then move to `qwen3.5:4b` or `gemma4:e4b` on the EliteDesk. Staying in the Gemma family keeps prompts portable.

| Where | Model | Why | Expected speed |
| --- | --- | --- | --- |
| Ollama cloud (now) | `gemma4:cloud` (31B) | Strong and needs no hardware. The same family has small local sizes, so prompts carry over. | Fast |
| EliteDesk 800 G3, CPU only | `qwen3.5:4b` | Widely recommended as the best all-round CPU-only model, including for structured extraction ([guide](https://www.popularai.org/p/best-cpu-only-local-llm-2026)). | About 6–10 tokens/s (estimate) |
| EliteDesk 800 G3, CPU only | `gemma4:e4b` | Alternative to compare against Qwen. | Similar |
| Mac Mini M6, 24 GB | `gemma4:26b` (A4B MoE) | Fits comfortably, quick, same family as the cloud model. `qwen3.6:27b` and `gpt-oss:20b` also fit ([overview](https://www.analyticsvidhya.com/?p=257217)). | Fast |

### EliteDesk notes

- On CPU, memory bandwidth limits speed more than the processor does. A newer i5-12400 runs Qwen 3.5 4B at about 15 tokens/s ([benchmark](https://bestllmfor.com/guide/llm-local-cpu-sans-gpu/)); the i5-6500T with DDR4 will be slower. The 6–10 tokens/s above is an estimate.
- That works out to about a minute per recipe import. Run imports as a background job: paste the URL, get notified, then review the matches.
- Make sure the RAM is installed as two sticks (dual channel). That roughly doubles memory bandwidth.
- Give Ollama a CPU limit in k3s so the app stays responsive during imports.

### Mac Mini notes

- The current Mac Mini lineup has been sold since September 2026. The M6 model starts at 16 GB and goes up to 24 or 32 GB at 170 GB/s. The M5 Pro offers 24, 48 or 64 GB at 307 GB/s ([Apple specs](https://support.apple.com/kk-kz/128108), [Apple newsroom](https://www.apple.com/newsroom/2026/08/apple-unveils-a-more-powerful-mac-mini-featuring-the-all-new-m6-and-m5-pro/)).
- US prices start at $899 for the M6 and $1,699 for the M5 Pro ([OWC](https://www.owc.com/ca/blog/apple-updates-mac-mini-lineup-with-m5-pro-and-new-m6-chips)).
- For this app alone, the M6 with 24 GB is plenty. Choose the M5 Pro with 48 GB or more only for bigger AI projects.

### Test set

Collect about 20 of your own recipes with the correct ingredient matches, and run each candidate model against them. Matching Swedish ingredient lines is a narrow task, so this tells you more than general benchmarks.

## Decisions and next steps

- **Meal slots:** breakfast, lunch, dinner and snacks. No extra slots.
- **History:** weight and food history are kept forever in SQLite. The weight trend gets more accurate as history grows.

* [ ] Write the full spec: data model, screens, calorie-target and trend calculations, build order
* [ ] Set up the Rust project (Axum, htmx, SQLite) for the MVP
* [ ] Build the 20-recipe test set and compare models

## Sources

- [Ollama cloud docs](https://docs.ollama.com/cloud)
- [Ollama cloud model lifecycle](https://docs.ollama.com/cloud/model-lifecycle.md)
- [Best CPU-only local LLMs in 2026](https://www.popularai.org/p/best-cpu-only-local-llm-2026)
- [Local LLM on CPU without GPU](https://bestllmfor.com/guide/llm-local-cpu-sans-gpu/)
- [5 best local LLMs for a Mac mini in 2026](https://www.analyticsvidhya.com/?p=257217)
- [Mac mini (M6 or M5 Pro) tech specs](https://support.apple.com/kk-kz/128108)
- [Apple newsroom: new Mac mini](https://www.apple.com/newsroom/2026/08/apple-unveils-a-more-powerful-mac-mini-featuring-the-all-new-m6-and-m5-pro/)
- [OWC: Mac mini lineup update](https://www.owc.com/ca/blog/apple-updates-mac-mini-lineup-with-m5-pro-and-new-m6-chips)
