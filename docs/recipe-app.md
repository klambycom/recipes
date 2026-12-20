# Plan: recipe and weight-loss tracker for the homelab

Dec 9, 2026 · @Christian

> This is the early brainstorm behind the app, not a list of decisions. Decisions are recorded as ADRs in [`docs/adr/`](adr/README.md). Two rows below are out of date. Users: login goes through Authelia forward auth, and all signed-in users share the recipes and foods ([ADR 0014](adr/0014-authelia-forward-auth-shared-data.md)). Access: network access ("Home network only") is not decided.

A web app for recipes, meal planning and food logging, with a calorie target that adapts to your real weight trend.

## Decisions

| Area | Decision |
| --- | --- |
| Users | One user, no login |
| Device | Phone and desktop |
| Tracking | Calories and protein |
| Food data | Livsmedelsverket first, plus Open Food Facts barcode scanning and manual entry |
| Day layout | Fixed slots: breakfast, lunch, dinner, snacks |
| Calorie target | Formula to start, then adapts to the real weight trend |
| Weigh-ins | Aim for weekly, but must cope with irregular weigh-ins |
| Goal | Goal weight plus a pace in kg/week |
| Portions | Servings and leftovers; portions vary but the batch total must add up |
| Cooking changes | Apply to that cook only; the recipe never changes |
| Recipe import | From a URL or pasted text, parsed by an LLM |
| Access | Home network only; meals eaten away are logged later |
| History | Kept forever |
| Stack | Rust (Axum), server-rendered pages with htmx, SQLite, on k3s |

## Recipes, batches and portions

A recipe is a template; each time you cook it, the app creates a batch with the amounts you actually used.

- **Recipe:** ingredients and a number of servings. Cooking never changes it.
- **Batch:** one actual cook. It starts as a copy of the recipe's ingredients, and you edit that copy while cooking, for example 500 g tomatoes instead of 400 g. Its calorie and protein totals come from what you really used.
- **Portion:** a logged share of a batch, such as 1 or 1.3 servings.
- **Reconciliation:** when you mark a batch as finished, every portion logged from it is scaled so the portions add up to exactly 100%. Totals for earlier days may change slightly as a result.

## Features

### Food database

- Livsmedelsverket's foods are imported into SQLite, so searching works without the internet.
- Barcode lookups go to Open Food Facts, and each scanned product is saved locally.
- **My foods:** reusable items, like a usual protein bar.
- **Quick estimate:** a label plus calories and protein, for example "Café sandwich, 450 kcal, 20 g protein".
- **Units per food:** for example "1 burk = 400 g" or "1 st ägg = 55 g".

### Recipes

- Import from a URL or pasted text. A local or cloud LLM parses each ingredient line and matches it to a food; details are in [recipe-import.md](recipe-import.md).
- A short review screen after import catches wrong gram estimates. Corrections are remembered, so the same line is matched right next time.

### Weekly meal plan

- A week grid with the four meal slots, filled with recipes or leftover servings from a planned batch.
- **Leftovers:** cook on Sunday and place servings on Monday and Tuesday lunch.
- Each day shows planned calories and protein against the target.
- **Shopping list:** ingredients summed across the week, without double counting leftovers.

### Daily log

- Planned meals show as pending. One tap confirms them, or you change the portion or swap the meal.
- Anything can be added to any slot: a batch portion, a food by weight, a saved food, a barcode or a quick estimate.
- A date picker allows logging meals eaten away from home afterwards.
- Days are marked complete, so the app can tell an unlogged day from a day of not eating.

### Weight and target

- **Starting target:** daily energy use estimated with the Mifflin-St Jeor formula from height, age, sex and activity, minus a deficit for the chosen pace. At about 7,700 kcal per kg, 0.5 kg/week is about −550 kcal/day.
- **Weight trend:** a line fitted to whatever weigh-ins exist, so irregular weighing works. Confidence is shown as lower when data is sparse.
- **Adaptive target:** once there are at least two weigh-ins about 2 weeks apart, the app compares the weight trend with logged intake. It estimates real energy use from that and moves the target gradually towards it, using only days marked complete.
- **On track:** the trend's kg/week compared with the goal pace, plus a projected date for the goal weight.
- **Safety limits:** the target never goes below a set minimum, and the app warns when weight loss exceeds about 1% of body weight per week.

## Technical catches

- **Barcode scanning needs HTTPS.** Browsers only allow camera access on secure pages, even on a local network. Use a Let's Encrypt certificate for a domain you own, or an internal certificate authority your phone trusts. The browser's built-in barcode detection isn't supported everywhere, especially on iPhone, so a small JavaScript barcode library is a safe fallback.
- **SQLite on k3s:** run a single replica on persistent storage, with the deployment strategy set to Recreate so two copies never run at once. Back up the database on a schedule, either with a CronJob running `sqlite3 .backup` or with Litestream.

## Build order

1. **MVP:** food database (Livsmedelsverket plus manual entry), quick estimates, daily log with slots, weight entries and the formula-based target.
2. **Recipes and batches:** ingredient adjustments while cooking and portion reconciliation.
3. **Weekly plan:** leftovers, one-tap confirm and the shopping list.
4. **Adaptive target** and the on-track view.
5. **Barcode scanning** and LLM recipe import.
