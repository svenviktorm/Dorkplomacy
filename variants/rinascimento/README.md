# Rinascimento

Italy in 1454. Based on [Rinascimento for vDiplomacy](https://www.vdiplomacy.com/variants.php?variantID=29), with two changes:

- France and Ferrara are one power, **France-Ferrara**.
- Pisa and Siena are one power, **Pisa-Siena**.

That leaves ten powers.

## Rules that differ from the standard game

- **The start.** The game starts in spring 1454.
- **Victory.** A power needs 33 of the 60 supply centers to win, and one of them must be **Roma**.
- **Builds.** A power can build on any supply center it owns and that is empty, not only its home centers.
- **Neutral armies.** Genève, Trento and Trieste each start with a neutral army.
  - Nobody orders these armies, so they always hold.
  - Other powers can support them.
  - A neutral army that is dislodged is disbanded.
  - Neutral armies never take supply centers.
- **Benevento.** The Papal army that starts in Benevento can't move until it is dislodged. It can still hold, support or be supported.
- **The first winter.** Some powers start with more units than supply centers. A power still in that state in the winter of 1454 disbands the difference.
- **Spheres of influence.** Some neutral centers are striped in a power's colours. They mark that power's sphere of influence and have no effect on the rules. A territory loses its stripes once a unit has been there, and is then coloured by who controls it.
  - Land without a center that a power owns at the start (such as Saluzzo or Adria) is striped in its colours too, until a unit has been there.
  - Land nobody owns is white.

## Credits

Rinascimento was designed by Emmanuele Ravaioli and Francesco Malossini. The map, the territories and the rules are from its webDiplomacy version, © 2011 Emmanuele Ravaioli and Oliver Auth. They are published under the GNU Affero General Public License, version 3 or later; see [LICENSE](LICENSE).

`variant.json`, `map.svg` and `render.json` are made from those files by [tools/rinascimento/build.py](../../tools/rinascimento/build.py), and are under the same licence. That is also where the changes listed above are made.
