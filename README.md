# Dorkplomacy

A Diplomacy server for playing with friends. Players log in to a website and
give orders in one of three ways: typing them, picking them from menus (like
vDiplomacy), or clicking on the map (like ImpDip's `.view_gui`). They can also
play from Discord, through a bot much like ImpDip's (see
[Discord](#discord)). The engine checks the orders and adjudicates each phase.
Every phase's orders and map are kept.

## Running the website

```sh
./run.sh                                  # http://127.0.0.1:3000
```

`run.sh` reads its settings from `.env` and starts the server. The first run
creates `.env` from `.env.example`; fill in the Discord bot's token and the
other settings there. `.env` is in `.gitignore`, so the token is never
committed. (`cargo run --release` works too, with the settings as
environment variables.)

The settings:

| Variable              | Default          | Meaning                                                    |
|-----------------------|------------------|------------------------------------------------------------|
| `DORK_ADDR`           | `127.0.0.1:3000` | where to listen; `0.0.0.0:3000` lets friends connect       |
| `DORK_DATA`           | `.`              | folder holding `variants/`, `games/`, `users.json`         |
| `DORK_ASSETS`         | `assets`         | the web pages                                              |
| `DORK_PUBLIC_URL`     | none             | the website's address as players reach it, for the bot's links; `https://` makes the login cookie `Secure` |
| `DORK_DISCORD_TOKEN`  | none             | the Discord bot's token; without it there is no bot        |
| `DORK_DISCORD_PREFIX` | `.`              | what the bot's commands start with                          |
| `DORK_TIMEZONE`       | the server's     | default time zone for new games' schedules (e.g. `Europe/Stockholm`) |

Anyone who can reach the website can register. After three wrong passwords in
a row for a user name, each further try has to wait 30 seconds.

How a game runs:

1. Someone creates a game on the front page and becomes its game master (GM).
2. Players join by picking a power. The GM starts the game. Powers nobody
   plays hold, and their units are disbanded if dislodged.
3. Each player enters orders. All three tabs edit the same set of orders, and
   every change is checked by the engine at once. Nobody sees anyone else's
   orders before the phase is processed.
4. A player who is done presses **Ready**, which locks their orders. When
   everyone who has something to order is ready, the phase is processed. The
   GM can also process it at any time.
5. The GM chooses the game's **settings** when creating it, and can change
   them at any time (on the game page, or with `.set` in Discord). See
   [Game settings](#game-settings).
6. The ◀ ▶ bar above the map shows every earlier phase: its map with all
   orders (failed ones in red) and a table of results.

### Game settings

| Setting | Choices | Default |
|---|---|---|
| When phases end | no deadlines; on chosen weekdays at a time (Mon, Wed, Fri at 20:00); every N days at a time; N hours after each phase starts | no deadlines |
| Time zone | the zone the times are in; daylight saving is handled | `DORK_TIMEZONE`, or the server's |
| Shortest phase | a phase that would be shorter ends at the time after instead | 12 hours |
| Retreats and builds | their own, shorter deadline (e.g. 12 hours), or the schedule | the schedule |
| Players who sent no orders by the deadline | run the phase anyway (their units hold); move the deadline by N hours, up to M times, then run it; pause the game until they order or the GM resumes it | run it |
| Run early | run a phase as soon as everyone is ready, or only at its deadline | on |
| Reminders | when players with empty orders are sent a DM before the deadline | 24, 6 and 1 hours |
| Auto-start | start by itself when every power has a player | off |
| Discord channel | where the bot posts results and maps | the channel of `.newgame` |

A player who sent at least one order isn't counted as missing; their units
without orders hold. Changing the schedule during a game sets the current
phase's deadline again, counted from now.

Each player chooses how the Discord bot tells them things. This is on the
front page under **Notifications**, or with `.notify` in Discord. A player
can set:
- their own reminder times, or none;
- whether they are mentioned when a phase begins;
- whether they are mentioned when a deadline moves or the game pauses;
- whether they hear in the game's channel, by DM, or both (reminders are
  always DMs).

They can also mute a single game, or give it its own reminder times. This is
on the game page, or with `.notify game`.

### Sandboxes

A sandbox is a private board for trying out tactics. Create one on the front
page ("New sandbox"), or press **Try in a sandbox** on any game's page. That
copies the position shown (the current one without anyone's pending orders,
or an earlier phase with the orders given then).

In a sandbox you order for every power, and everyone's orders are drawn on
the map. Clicking any power's unit switches to ordering for that power, or
pick a power from the row of chips above the order tabs. There is no Ready
button:

- **Process phase** runs the phase straight away.
- **Undo phase** goes back one phase, with the orders that were given, so you
  can change one and run it again. **Go back to …** on an earlier phase's
  results goes back further.
- **Edit position** sets up any board. Pick Army, Fleet, Supply center or
  Remove and a power, then click the map. Click the same unit again to remove
  it, and pick the season and year. The engine checks every change (no armies
  at sea, fleets need a coast), and changing the board drops the orders given
  so far.

Others can open your sandbox's link and look, but only you can change it.

### On phones

On narrow screens the game page shows one part at a time: **Map**, **Orders**
or **Game** (status and powers), switched by the bar at the bottom.

On the map, a unit is picked by clicking or tapping anywhere in its province,
not just on its small symbol. In a retreat phase, that picks the dislodged
unit. Touch screens have no right-click. After you tap a unit, buttons under the map do
what right-clicking does: **Hold**, **Support…** (then tap the unit to
support), **Convoy…** and **Cancel**. Long-pressing works too, on phones
where it acts as a right-click. The Menus tab is often the easiest way to
order on a small screen.

### Serving over HTTPS

To play over the internet, put the server behind a reverse proxy that serves
HTTPS. [Caddy](https://caddyserver.com) gets and renews a Let's Encrypt
certificate by itself. With your domain pointing at the machine and ports 80
and 443 forwarded to it, `/etc/caddy/Caddyfile` is:

```
dork.example.com {
    encode zstd gzip
    reverse_proxy 127.0.0.1:3000
}
```

Then start Caddy (`sudo systemctl enable --now caddy`) and set in `.env`:

```sh
DORK_ADDR=127.0.0.1:3000                  # only Caddy reaches the server
DORK_PUBLIC_URL=https://dork.example.com
```

When `DORK_PUBLIC_URL` starts with `https://`, the session cookie is marked
`Secure`. The browser then sends it only over HTTPS, so log in through that
address, not `http://127.0.0.1:3000`.

## Discord

The server can run a Discord bot, in the style of ImpDip's. Players send it
their orders, and it posts each phase's results and map in the game's channel.
It sends players with empty orders a DM before the deadline.

### Setting it up

1. On the [Discord developer portal](https://discord.com/developers/applications),
   create an application, and under **Bot**:
   - copy its token;
   - turn on **Message Content Intent**, so the bot can read commands.
2. Put the token in `.env` as `DORK_DISCORD_TOKEN`. Put the website's
   public address, used for login links, in `DORK_PUBLIC_URL`. Then start
   the server with `./run.sh`.
3. The server prints an invite link once the bot has logged in. Open it to
   add the bot to your Discord server. The link asks for these
   permissions:
   - view channels, read message history
   - send messages, attach files, embed links
   - manage messages, used to delete orders posted where everyone can see them

Discord shows maps as PNG pictures, drawn with the fonts installed on the
server. Any sans-serif font will do.

### Playing

A game's **main channel** is where the bot posts:
- when the game starts;
- every phase's orders and results, with the map;
- the new phase's map, pinging the players who need to order;
- when the deadline moves or the game pauses because players sent no orders;
- the end of the game.

Before the deadline, the bot sends a **DM** to each player who still has empty
orders (units without an order, or builds and disbands not chosen), at the
times they chose (or the game's). Players who have ordered everything, or
marked their orders ready, aren't reminded. Nothing is posted in the channel,
and players need a linked Discord account to be reminded.

Orders are secret, so they never go in the main channel. If someone posts
them there, the bot deletes the message. Orders go in a **DM to the bot**,
or in a power's private **orders channel**.

| Command                       | What it does                                                                    |
|-------------------------------|---------------------------------------------------------------------------------|
| `.order A Par - Bur`          | add or change orders, one per line (code blocks are fine). A new order for a unit replaces its old one |
| `.remove A Par` / `.clear`    | remove one unit's order (or several, separated by commas) / all of them         |
| `.orders`                     | your orders, and the units still without one (sent by DM if asked in public)   |
| `.ready` / `.unready`         | mark your orders final (as the website's Ready button)                          |
| `.map`                        | the current map; in a DM or orders channel, with your orders                    |
| `.map 3`                      | the 3rd processed phase's map, with its orders and results                      |
| `.status`                     | phase, deadline and who plays what; in a DM, also how far your own orders are   |
| `.settings`                   | the game's settings                                                             |
| `.notify`                     | how the bot tells you things: `.notify reminders 12h 1h` (`off`, `default`), `.notify phase off`, `.notify alerts off`, `.notify via dm` (`channel`, `both`), `.notify game mute` / `unmute` / `reminders 2h` |
| `.games` / `.use <id>`        | your games and games with open powers / pick the game your DMs are about       |
| `.join <power>` / `.leave`    | take a power (leaving only works before the start)                              |
| `.web`                        | a one-time login link for the website (to order by clicking on the map)        |
| `.link CODE`                  | link your website account (press **Link Discord** on the front page for a code) |
| `.help`                       | the list of commands                                                            |

The game master's commands:

| Command                         | What it does                                                         |
|---------------------------------|----------------------------------------------------------------------|
| `.newgame [map] <name> [#channel]` | a new game (standard map unless another is named), posted here or in `#channel` |
| `.set <setting> <value>`        | change a setting, before or during the game: `.set channel #maps`, `.set schedule mon wed fri 20:00`, `.set schedule every 2d 20:00`, `.set schedule off`, `.set retreats 12h`, `.set minimum 12h`, `.set timezone Europe/Stockholm`, `.set missed process` / `pause` / `extend 24h x2`, `.set early off`, `.set reminders 24h 6h 1h`, `.set autostart on` |
| `.resume`                       | restart a paused game, with a new deadline                           |
| `.game <id>` / `.game off`      | make this the main channel of a game from the website / stop        |
| `.orderchannel <power>`         | make this (private) channel the power's orders channel (`off` to stop) |
| `.start`                        | start the game                                                       |
| `.process`                      | process the phase now                                                |
| `.remind`                       | DM the players who still have empty orders                           |
| `.deadline 24h`                 | this phase's deadline (`2d`, `1d12h`, `90m`; `off` for none)         |
| `.deadline every 48h`           | each phase gets 48 hours (the same as `.set schedule 48h`)           |

ImpDip's names work too: `.view_orders`, `.view_map`, `.remove_order`,
`.adjudicate`, `.ping_players`, `.view_gui`. With no main channel or orders
channel, a DM is about the game the player is in. A player in several games
picks one with `.use <id>`.

### Accounts

Discord players don't need to register on the website. The first time
someone joins a game from Discord, the bot makes them an account named after
their Discord user name. It has no password: `.web` sends a login link
instead. If they already have a website account, they press **Link Discord**
on the front page and send the bot the code shown (`.link CODE`). If the bot
had already made them an account, its games pass to the website account.

## Layout

```text
src/                    the web server (axum): storage/, variant/, game/, web/,
                        discord/ (the bot)
assets/                 the website: index.html (lobby), game.html, js/, css/
render/                 draws positions and orders as SVG (used by server and CLI)
variants/<id>/          variant folders (see below): standard, rinascimento
games/<id>/             one folder per game, created by the server (see below)
engine/
  orders.par            order grammar (Parol); build.rs turns it into the parser
  src/parser/           text -> orders (generated_parser.rs and grammar_trait.rs
                        are generated: edit orders.par, not them)
  src/variant.rs        the variant (map) file format and its validation
  src/map.rs            board queries: provinces, coasts, adjacencies, powers
  src/order.rs          order types and standard notation
  src/game.rs           game state, order validation, phases, retreats, builds
  src/save.rs           the saved-game format
  src/adjudicate.rs     movement resolution
  src/options.rs        every legal order for a power (for the menus and the map)
  tests/datc.rs         DATC test cases
  tests/game_flow.rs    whole turns through the text interface
  tests/options.rs      the options agree with what the engine accepts
cli/src/main.rs         the `dork` command
```

## Writing orders

One order per line (or several separated by `;`). Case doesn't matter, and
provinces can be abbreviated or written out. `#` and `//` start comments.

| Order          | Examples                                                          |
|----------------|-------------------------------------------------------------------|
| Hold           | `A Par H`, `A Par holds`, `A Par`                                 |
| Move           | `A Par - Bur`, `A Par -> Bur`, `Army Paris to Burgundy`           |
| Move by convoy | `A Lon - Bel via convoy` (only needed between adjacent provinces) |
| Support        | `A Mar S A Par - Bur`, `F Nth S F Lon` (support to hold)          |
| Convoy         | `F Nth C A Lon - Bel`                                             |
| Retreat        | `A Mun R Boh`, `A Mun - Boh`                                      |
| Disband        | `A Mun D`, `Disband A Mun`, `Remove A Mun`                        |
| Build          | `Build A Par`, `B F StP/nc`                                       |
| Waive a build  | `Waive`                                                           |

The unit type (`A`/`F`) may be left out. Coasts can be written `Spa/nc`,
`Spa(nc)`, `Spa nc` or `Spain (north coast)`; they are only needed when a
fleet could otherwise end up on either coast.

A line like `England:` labels the orders after it. When a player submits,
their own orders replace anything they sent before; each order is accepted or
rejected separately with a reason ("the unit in Paris belongs to France",
"say which coast of Spain to move to", ...).

## Variants

A variant is a folder in `variants/`:

```text
variants/standard/
  variant.json   the board: powers, territories, borders (the engine's format)
  Diplomacy.svg  optional: the blank map picture (map.svg, or any .svg file)
  render.json    optional: sizes for drawing on it, {"unit_radius": 7, "stroke_width": 1.5}
```

`variants/standard/variant.json` is the standard board and a full example.
The format (documented at the top of
`engine/src/variant.rs`) lists powers with their home centers and starting
units, and territories with their type (`land`, `coast`, `sea`), supply
center flag, starting owner and borders (`army`, `fleet` or `both`).
Split coasts are separate territories such as `"SPA/nc"` with
`"parent": "SPA"`. Province names and aliases are optional; players can
always use the territory keys.

```sh
cargo run -p dorkplomacy-cli -- variant variants/my_map        # check a map (and its picture)
cargo run -p dorkplomacy-cli -- new game.json variants/my_map  # play on it
```

Loading checks the whole file and lists every problem: borders listed from
only one side or with different kinds, unknown neighbours, fleet borders to
land, missing starting units, names that clash with order keywords, and so
on. It can't tell a missing border from a deliberate one, so compare a new
map against the real board too.

Saved games carry a copy of their variant, so later edits to a map file
don't affect games already running on it. The server also copies the whole
variant folder into each new game.

### Making your own

We recommend [Diplo Map Tracer](https://snake-eyes.io/diplo_map_tracer/) for
making a new variant. It runs in the browser: load a picture of your map (PNG,
JPG or WebP), click to place the territories, then set their borders and who
owns what. Press **Export JSON**, save the file as
`variants/my_map/variant.json`, and check it with the `variant` command above.

The tool exports the board, not a picture to play on. Add an SVG for that, as
described below; without one, the schematic map is used.

### The map picture

If the variant folder has an SVG picture (`map.svg`, or else the first
`.svg` file), the game is drawn on it. Otherwise a schematic map is drawn
from the territory positions and borders. Everything works on the schematic,
so a variant is playable before it has artwork.

The picture is used as it is, except for three changes:
- **Provinces** are found by id. An element whose id is a territory key
  (any case, e.g. `<path id="PAR">`) is that province's shape. If the id is
  on a label (`<text id="Par">`), the shape is the `<g>` around the label. A
  piece drawn in a group of its own continues an open outline of its
  province, as Bulgaria and St Petersburg do in the standard picture. Such a
  piece joins that province. These shapes are what you click on the website.
- **Supply centers** are elements with id `sc`. Each belongs to the province
  it is drawn in, and is filled in its owner's colour. Unowned centers keep
  the picture's own colour.
- **Unit pictures** (elements with id `A` or `F`, e.g. the starting units)
  are removed, since the units are drawn from the game.

`dork variant variants/my_map` reports what it found: which provinces have
no shape and which centers no marker.

Units and order arrows are drawn at each territory's `_pos` in
`variant.json`. Split coasts (`SPA/nc`) have their own `_pos` for fleets.
These must be in the picture's coordinates. `dork positions` works them out
from the picture and writes them into the folder's `variant.json`:

```sh
cargo run -p dorkplomacy-cli -- positions variants/my_map
cargo run -p dorkplomacy-cli -- render game.json --map variants/my_map --positions   # check them
```

How `dork positions` places units:
- **Provinces:** the spot inside the shape that is farthest from its edges,
  its label and its supply-center marker.
- **Coasts:** the spot nearest to the neighbours only that coast borders,
  e.g. Gascony for Spain's north coast.

Territories without a shape keep their old position. Positions can be
fine-tuned by hand afterwards.

Land provinces are coloured in a light shade of the power that last had a
unit in them, starting with the home centers. A province changes colour as
soon as another power moves in, and keeps it when the unit leaves. Seas are
never coloured. This is cosmetic: supply-center ownership still changes only
after fall turns, and the marker shows the owner.

## Rules

The adjudicator follows Lucas Kruijswijk's algorithm from the DATC. Where the
DATC leaves a choice:

- Convoy paradoxes use the Szykman rule: the convoyed army holds.
- An army moving to an adjacent province goes by convoy if it says
  `via convoy`, or if one of its own fleets is ordered to convoy it.
- A fleet moving to a split-coast province must name the coast if both are
  reachable; supports never need a coast.
- Orders that can't be carried out (moving to a non-adjacent province,
  supporting a move the supporter can't reach, ...) are rejected when
  submitted, so the unit holds.
- Civil disorder (too few disbands ordered) removes the units farthest from
  the power's owned home centers: armies count steps through any province,
  fleets along coasts and seas; fleets go before armies, then alphabetical.
- A variant may set `victory_centers`; by default it's more than half the
  supply centers (18 on the standard map).

## Playing from the command line

```sh
cargo run -p dorkplomacy-cli -- new game.json                        # standard map
cargo run -p dorkplomacy-cli -- orders game.json france france.txt   # or pipe orders on stdin
cargo run -p dorkplomacy-cli -- show game.json                       # board + who has ordered
cargo run -p dorkplomacy-cli -- process game.json                    # adjudicate the phase
cargo run -p dorkplomacy-cli -- history game.json
```

Units without orders hold, and their result is `NMR` (no moves received).
Dislodged units without orders disband (`NMR, disbanded`), and unordered
builds are waived. Retreat and adjustment phases with nothing to
decide are skipped.

### Drawing maps

`dork render` draws a game as SVG, in ImpDip's style:
- moves are arrows; convoyed moves curve through the fleets;
- supports are dashed curves, ending in an arrowhead (support to move) or a
  ball (support to hold);
- armies are circles and fleets upside-down triangles, in their power's colour;
- holds are rings and convoys are dotted rings;
- failed orders are red, retreats orange, builds get a green ring, and
  disbands a red cross;
- supply centers are filled in their owner's colour, and land provinces in a
  light shade of whoever last moved into them.

```sh
dork render game.json                       # the position with the orders submitted
dork render game.json orders.txt            # ... with these orders instead
dork render game.json orders.txt --results  # adjudicate them and show what happened
dork render game.json -o map.svg --map variants/standard
```

The orders file uses the same text as everywhere else. Label each power's
orders with a line like `France:`, or let the units say whose they are.

## Game folders

The server keeps each game in `games/<id>/`:

```text
meta.json          name, variant, GM (a sandbox's owner), players, who is ready, list of processed phases
game.json          the current state, including orders submitted so far
variant/           copy of the variant folder
phases/001_S1901M/ one folder per phase (S/F/W, year, Movement/Retreats/Adjustments)
  submissions.jsonl  every submission as typed, with time, user and what was rejected
  orders.txt         the final orders of every power
  before.json        the full game just before adjudication (loads like any save file)
  results.json       the result of every order
  orders.svg         the map with all the orders and how they went
```

Accounts are in `users.json` (argon2 password hashes, linked Discord users),
logins in `sessions.json`, and the bot's channels in `discord.json`. These
and `games/` are in `.gitignore`.

## Development

```sh
cargo test --workspace
```

Changing `engine/orders.par` regenerates the parser on the next build. The
website is plain JavaScript modules with no build step: edit `assets/` and
reload the page.

## Licence

Dorkplomacy is free software under the GNU Affero General Public License,
version 3 or later; see [LICENSE](LICENSE). If you run a changed version that
others use over a network, the licence requires you to offer them its source
code.

The maps come from others:

| Map | By | Licence |
|---|---|---|
| [Standard](variants/standard/README.md) (`Diplomacy.svg`) | Martin Asal and PharaohCrab, [Wikimedia Commons](https://commons.wikimedia.org/wiki/File:Diplomacy.svg) | [CC BY-SA 3.0](https://creativecommons.org/licenses/by-sa/3.0/) |
| [Rinascimento](variants/rinascimento/README.md) | Emmanuele Ravaioli, Francesco Malossini and Oliver Auth | AGPL, version 3 or later |
