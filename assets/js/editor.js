// Setting up the board by hand in a sandbox. Pick a tool (army, fleet,
// supply center, remove) and a power, then click the map:
//   army / fleet    puts one of the power's units there, replacing whatever
//                   stood there (click the same unit again to remove it)
//   supply center   gives the center to the power (again: nobody owns it)
//   remove          takes away the unit there
// Every change is sent to the server straight away, which checks it (no
// armies at sea) and drops the orders given so far.

import { api, el, swatch } from './api.js';
import { unitProvince } from './orders.js';

const TOOLS = [
  ['A', 'Army', 'Put an army of the chosen power there; click it again to remove it'],
  ['F', 'Fleet', 'Put a fleet of the chosen power there; click it again to remove it'],
  ['sc', 'Supply center', 'Give the supply center to the chosen power; click again so nobody owns it'],
  ['remove', 'Remove', 'Take away the unit there'],
];

const brush = { tool: 'A', power: null };
let message = null;
let busy = false;

export function start(app) {
  app.editing = true;
  message = null;
  if (!brush.power) brush.power = app.power || app.view.powers[0].key;
  app.render();
}

export function stop(app) {
  app.editing = false;
  message = null;
  app.render();
}

/** The position on the board, in the form the server takes it. */
function position(view) {
  return {
    year: view.phase.year,
    season: view.phase.season,
    units: view.units.filter((u) => !u.retreating).map((u) => ({ power: u.power, unit: u.unit })),
    centers: { ...view.centers },
  };
}

async function send(app, pos) {
  if (busy) return;
  busy = true;
  try {
    await api(`/api/games/${app.id}/position`, { method: 'POST', body: pos });
    message = null;
    await app.reload(true);
  } catch (e) {
    message = e.message;
    app.render();
  } finally {
    busy = false;
  }
}

export async function click(app, where, e) {
  const view = app.view;
  const prov = where.province;
  const t = view.territories.find((x) => x.place === prov);
  if (!t || busy) return;
  const pos = position(view);
  const at = pos.units.findIndex((u) => unitProvince(u.unit) === prov);
  const there = at >= 0 ? pos.units[at] : null;
  const say = (text) => {
    message = text;
    app.render();
  };
  switch (brush.tool) {
    case 'remove':
      if (!there) return say(`There is no unit in ${t.name}.`);
      pos.units.splice(at, 1);
      break;
    case 'sc':
      if (!t.supply_center) return say(`${t.name} isn't a supply center.`);
      if (pos.centers[prov] === brush.power) delete pos.centers[prov];
      else pos.centers[prov] = brush.power;
      break;
    case 'A':
      if (t.kind === 'sea') return say(`Armies can't go to sea (${t.name}).`);
      if (there) pos.units.splice(at, 1);
      if (!(there && there.power === brush.power && there.unit.startsWith('A '))) {
        pos.units.push({ power: brush.power, unit: `A ${prov}` });
      }
      break;
    case 'F': {
      if (t.kind === 'land') return say(`Fleets can't go inland (${t.name}).`);
      if (there && there.power === brush.power && there.unit.startsWith('F ')) {
        pos.units.splice(at, 1);
        break;
      }
      const coasts = view.territories.filter((x) => x.coast && x.province === prov).map((x) => x.place);
      let place = prov;
      if (coasts.length) {
        place = coasts.includes(where.place)
          ? where.place
          : await app.map.choose(e, 'Which coast?', coasts.map((c) => ({ label: app.names.place(c), value: c })));
        if (!place) return undefined;
      }
      if (there) pos.units.splice(at, 1);
      pos.units.push({ power: brush.power, unit: `F ${place}` });
      break;
    }
    default:
      return undefined;
  }
  return send(app, pos);
}

/** The tools, shown under the map while editing. */
export function renderBar(app, box) {
  box.classList.toggle('hidden', !app.editing);
  if (!app.editing) return;
  const v = app.view;
  const season = el('select', {
    'aria-label': 'Season',
    onchange: (e) => send(app, { ...position(v), season: e.target.value }),
  }, el('option', { value: 'Spring' }, 'Spring'), el('option', { value: 'Fall' }, 'Fall'), el('option', { value: 'Winter' }, 'Winter (builds)'));
  season.value = v.phase.season;
  const year = el('input', {
    type: 'number', min: 1, max: 9999, value: v.phase.year, 'aria-label': 'Year', class: 'year',
    onchange: (e) => send(app, { ...position(v), year: Number(e.target.value) }),
  });
  box.replaceChildren(...[
    el('div', {}, el('strong', {}, 'Editing the position'),
      el('span', { class: 'muted' }, ' · click the map. Changing the board clears the orders given so far.')),
    el('div', { class: 'button-row' }, TOOLS.map(([key, label, title]) => el('button', {
      class: brush.tool === key ? 'active' : '',
      title,
      onclick: () => {
        brush.tool = key;
        message = null;
        app.render();
      },
    }, label))),
    el('div', { class: 'power-chips' }, v.powers.map((p) => el('button', {
      class: `chip${p.key === brush.power ? ' active' : ''}`,
      onclick: () => {
        brush.power = p.key;
        app.render();
      },
    }, swatch(p.color), p.name))),
    el('div', { class: 'button-row' }, season, year,
      el('span', { class: 'spacer' }),
      el('button', {
        onclick: () => confirm('Take every unit off the board?') && send(app, { ...position(v), units: [] }),
      }, 'Clear units'),
      el('button', { class: 'primary', onclick: () => stop(app) }, 'Done')),
    v.phase.kind === 'Retreat'
      ? el('div', { class: 'muted' }, 'Changing the board here skips the retreats (dislodged units are removed).')
      : null,
    message ? el('div', { class: 'bad' }, message) : null,
  ].filter(Boolean));
}
