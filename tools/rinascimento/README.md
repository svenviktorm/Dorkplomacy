# Building the Rinascimento variant

These scripts make [variants/rinascimento](../../variants/rinascimento) from vDiplomacy's Rinascimento files:

```sh
tools/rinascimento/fetch.sh                  # downloads into tools/rinascimento/vdiplomacy (git ignores it)
python3 -I tools/rinascimento/build.py tools/rinascimento/vdiplomacy
cargo run -p dorkplomacy-cli -- variant variants/rinascimento   # check the result
```

`build.py` needs only the Python standard library.

## Where the variant comes from

| File | What `build.py` takes from it |
| --- | --- |
| `install.php` | Territories, their types and supply centers. Borders, with which units can cross each one. Unit positions, used as `_pos`. |
| `adjudicatorPreGame.php` | The starting units. |
| `variant.php` | The start year and the number of centers needed to win. |
| `drawMap.php` | The powers' colours, and the neutral territories drawn in a power's colour (`nsc_info`, which become `influence`). |
| `resources/map.png` | The province shapes, traced from its single-colour patches. Also its line art: borders, mountains and coats of arms. |
| `resources/mapNames.png` | The names, and the city icons where supply-center markers go. |

## The recipe at the top of `build.py`

The recipe holds what the source files don't say:

- **`POWERS`** maps original countries to powers. This is where France and Ferrara become France-Ferrara, and Pisa and Siena become Pisa-Siena.
- **`COLORS`** overrides power colours. Pisa-Siena gets a stronger orange because Pisa's original colour looks almost the same as neutral land once it is tinted.
- **`TERRITORIES`** gives each territory its key, its display name and other names players may type (`GNV` Genève: Geneve, Geneva, Ginevra).
- **`IMMOBILE`**, **`VICTORY_REQUIRES`** and **`VICTORY_CENTERS`** hold the special rules.
- **`EXTRA_SEEDS`** gives extra points for territories whose patch in `map.png` is in more than one piece. Pantelleria and Malta include their water.

## Comparing borders

`--graph FILE.svg` compares the borders with an adjacency graph drawn over vDiplomacy's small map:

- one point per territory;
- black lines for army borders;
- orange lines for fleet borders;
- yellow lines for borders both can cross.

It then lists where the graph and `install.php` disagree.

## Licence

Rinascimento for webDiplomacy is © 2011 Emmanuele Ravaioli and Oliver Auth, under the GNU Affero General Public License, version 3 or later. The generated files are under the same licence; see [variants/rinascimento/LICENSE](../../variants/rinascimento/LICENSE).
