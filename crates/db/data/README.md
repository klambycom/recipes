# Food data

## `livsmedelsverket.csv`

Foods from Livsmedelsverket's food composition database (Livsmedelsdatabasen), with their Swedish and English names and kcal, protein, carbohydrates and fat per 100 g. The app embeds the file and loads it into the `food` table at startup.

- **Source:** [Livsmedelsverket](https://www.livsmedelsverket.se/), the Swedish Food Agency, [Livsmedelsdatabasen](https://soknaringsinnehall.livsmedelsverket.se/).
- **API:** `https://dataportal.livsmedelsverket.se/livsmedel/api/v1`
- **Version:** 2026-07-01 (fetched on 2026-12-13), 2,606 foods.
- **License:** [Creative Commons Attribution 4.0 International (CC BY 4.0)](https://creativecommons.org/licenses/by/4.0/).

### Columns

| Column      | Content                                                        |
| ----------- | -------------------------------------------------------------- |
| `number`    | Livsmedelsverket's food number                                 |
| `name`      | Swedish name                                                   |
| `name_en`   | English name                                                   |
| `kcal`      | Energy (`ENERC`, kcal) per 100 g                               |
| `protein_g` | Protein (`PROT`) in grams per 100 g                            |
| `carbs_g`   | Available carbohydrates (`CHO`) in grams per 100 g             |
| `fat_g`     | Total fat (`FAT`) in grams per 100 g                           |
| `version`   | The food's version timestamp from the API                      |

The dataset version is the date of the newest `version`. The API has no version for the whole dataset.

### Changes from the source

- Only the four nutrients above are kept. Nutrient values are otherwise unchanged, though whole numbers are written with `.0` (`884` becomes `884.0`).
- Names are trimmed of surrounding spaces, and repeated spaces inside them are collapsed into one. In this version that changed 49 Swedish and 171 English names.
- The foods are sorted by number and written as CSV.

### Updating

Run `just fetch-foods`. It needs internet access and takes about 10 minutes. The tool fetches every food from the API, checks the values with the same rules as the app, and replaces this file only if the whole run succeeds. If it fails because a food differs between the Swedish and English lists, the data probably changed during the run; run it again.

Update the version and the number of foods above, review the diff, and commit the new file. The app loads it at the next startup if its version is newer than the stored one, or if the version is the same and the content differs.
