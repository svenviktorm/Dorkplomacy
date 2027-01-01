// Ordering with menus, one sentence per unit, as on webDiplomacy/vDiplomacy:
//   The army at Paris [support move] to [Burgundy] from [army in Marseilles].
// Every list only offers what the server says is possible. A row is sent as
// soon as it is complete; rows still being filled in are kept as drafts.

import { el } from './api.js';
import { parseOrder, province, unitProvince } from './orders.js';

/** Unit (or build row number) to the half-filled row the player is editing. */
let drafts = new Map();

export function reset() {
  drafts = new Map();
}

export function render(app, box) {
  const opts = app.options;
  if (!opts) {
    box.append(el('p', { class: 'muted' }, 'No choices to make right now.'));
    return;
  }
  if (opts.kind === 'movement') movement(app, box, opts.units);
  else if (opts.kind === 'retreat') retreats(app, box, opts.units);
  else adjustments(app, box, opts);
}

// ----- Building blocks -----------------------------------------------------------

/** A <select> with an empty first entry; `choices` are [value, label]. */
function select(choices, value, onchange, disabled) {
  const s = el('select', { disabled, onchange: (e) => onchange(e.target.value) },
    el('option', { value: '' }, '…'),
    choices.map(([v, label]) => el('option', { value: v }, label)));
  s.value = choices.some(([v]) => v === value) ? value : '';
  return s;
}

function row(done, ...parts) {
  return el('div', { class: `order-row${done ? ' done' : ''}` }, ...parts, el('span', { class: 'end' }, done ? '.' : ''));
}

/** A row that has started but isn't complete ends in "…". */
function unfinished(...parts) {
  return el('div', { class: 'order-row' }, ...parts, el('span', { class: 'end' }, '…'));
}

const byLabel = (a, b) => a[1].localeCompare(b[1]);

// ----- Movement ---------------------------------------------------------------------

const TYPES = [['hold', 'hold'], ['move', 'move'], ['support_hold', 'support hold'], ['support_move', 'support move'], ['convoy', 'convoy']];

/** The row for a unit from the order the server has for it. */
function stateFromOrder(o) {
  if (!o) return { type: '' };
  switch (o.kind) {
    case 'hold': return { type: 'hold' };
    case 'move': return { type: 'move', to: o.to, via: o.viaConvoy ? 'convoy' : 'land' };
    case 'support': return o.to ? { type: 'support_move', to: province(o.to), from: o.target } : { type: 'support_hold', from: o.target };
    case 'convoy': return { type: 'convoy', to: province(o.to), from: o.target };
    default: return { type: '' };
  }
}

/** The order text for a complete row, or null. */
function movementOrder(u, s) {
  switch (s.type) {
    case 'hold': return `${u.unit} H`;
    case 'move': {
      const m = u.moves.find((x) => x.to === s.to);
      if (!m) return null;
      const via = m.land && m.convoy && s.via === 'convoy' ? ' via convoy' : '';
      return `${u.unit} - ${s.to}${via}`;
    }
    case 'support_hold': return s.from ? `${u.unit} S ${s.from}` : null;
    case 'support_move': return s.to && s.from ? `${u.unit} S ${s.from} - ${s.to}` : null;
    case 'convoy': return s.to && s.from ? `${u.unit} C ${s.from} - ${s.to}` : null;
    default: return null;
  }
}

/** Fills in fields that have only one possible value. */
function autofill(u, s) {
  const one = (list) => (list.length === 1 ? list[0] : undefined);
  if (s.type === 'move' && !s.to) s.to = one(u.moves.map((m) => m.to));
  if (s.type === 'support_hold' && !s.from) s.from = one(u.support_hold);
  if (s.type === 'support_move') {
    if (!s.to) s.to = one(Object.keys(u.support_move));
    if (s.to && !s.from) s.from = one(u.support_move[s.to] || []);
  }
  if (s.type === 'convoy') {
    if (!s.to) s.to = one(Object.keys(u.convoy));
    if (s.to && !s.from) s.from = one(u.convoy[s.to] || []);
  }
  return s;
}

function movement(app, box, units) {
  const names = app.names;
  const current = new Map(app.orders.map((o) => [parseOrder(o).unit, parseOrder(o)]));
  const disabled = !app.canEdit();
  if (units.length === 0) box.append(el('p', { class: 'muted' }, 'You have no units.'));

  for (const u of units) {
    const s = drafts.get(u.unit) || stateFromOrder(current.get(u.unit));
    const change = (patch) => {
      const next = autofill(u, { ...s, ...patch });
      const text = movementOrder(u, next);
      if (next.type === '') {
        drafts.delete(u.unit);
        app.setOrder(u.unit, null);
      } else if (text) {
        drafts.delete(u.unit);
        app.setOrder(u.unit, text);
      } else {
        drafts.set(u.unit, next);
        app.render();
      }
    };

    const types = TYPES.filter(([t]) => t !== 'convoy' || Object.keys(u.convoy).length > 0);
    const parts = [
      el('span', {}, names.unitAt(u.unit), ' '),
      select(types, s.type, (type) => change({ type, to: undefined, from: undefined, via: undefined }), disabled),
    ];
    if (s.type === 'move') {
      const moves = u.moves.map((m) => [m.to, `${names.place(m.to)}${m.land ? '' : ' (via convoy)'}`]).sort(byLabel);
      parts.push(' to ', select(moves, s.to, (to) => change({ to, via: undefined }), disabled));
      const m = u.moves.find((x) => x.to === s.to);
      if (m && m.land && m.convoy) {
        parts.push(' ', select([['land', 'via land'], ['convoy', 'via convoy']], s.via || 'land', (via) => change({ via }), disabled));
      }
    } else if (s.type === 'support_hold') {
      const targets = u.support_hold.map((t) => [t, `the ${names.unit(t)}`]).sort(byLabel);
      parts.push(' ', select(targets, s.from, (from) => change({ from }), disabled));
    } else if (s.type === 'support_move') {
      const dests = Object.keys(u.support_move).map((d) => [d, names.place(d)]).sort(byLabel);
      parts.push(' to ', select(dests, s.to, (to) => change({ to, from: undefined }), disabled));
      if (s.to) {
        const from = (u.support_move[s.to] || []).map((t) => [t, `the ${names.unit(t)}`]).sort(byLabel);
        parts.push(' from ', select(from, s.from, (f) => change({ from: f }), disabled));
      }
    } else if (s.type === 'convoy') {
      const dests = Object.keys(u.convoy).map((d) => [d, names.place(d)]).sort(byLabel);
      parts.push(' an army to ', select(dests, s.to, (to) => change({ to, from: undefined }), disabled));
      if (s.to) {
        const from = (u.convoy[s.to] || []).map((a) => [a, names.place(unitProvince(a))]).sort(byLabel);
        parts.push(' from ', select(from, s.from, (f) => change({ from: f }), disabled));
      }
    }
    const done = !!movementOrder(u, s);
    if (s.type === '') parts.push(el('span', { class: 'muted' }, ' (holds unless ordered)'));
    box.append(done || s.type === '' ? row(done, ...parts) : unfinished(...parts));
  }
}

// ----- Retreats ---------------------------------------------------------------------

function retreats(app, box, units) {
  const names = app.names;
  const current = new Map(app.orders.map((o) => [parseOrder(o).unit, parseOrder(o)]));
  const disabled = !app.canEdit();
  for (const u of units) {
    const o = current.get(u.unit);
    const s = drafts.get(u.unit) || (o ? { type: o.kind, to: o.to } : { type: '' });
    const change = (patch) => {
      const next = { ...s, ...patch };
      if (next.type === 'retreat' && !next.to && u.retreats.length === 1) next.to = u.retreats[0];
      if (next.type === '') {
        drafts.delete(u.unit);
        app.setOrder(u.unit, null);
      } else if (next.type === 'disband') {
        drafts.delete(u.unit);
        app.setOrder(u.unit, `${u.unit} D`);
      } else if (next.to) {
        drafts.delete(u.unit);
        app.setOrder(u.unit, `${u.unit} R ${next.to}`);
      } else {
        drafts.set(u.unit, next);
        app.render();
      }
    };
    const types = u.retreats.length ? [['retreat', 'retreat'], ['disband', 'disband']] : [['disband', 'disband']];
    const parts = [
      el('span', {}, names.unitAt(u.unit), ' (dislodged) '),
      select(types, s.type, (type) => change({ type, to: undefined }), disabled),
    ];
    if (s.type === 'retreat') {
      const to = u.retreats.map((r) => [r, names.place(r)]).sort(byLabel);
      parts.push(' to ', select(to, s.to, (t) => change({ to: t }), disabled));
    }
    const done = s.type === 'disband' || (s.type === 'retreat' && !!s.to);
    if (s.type === '') parts.push(el('span', { class: 'muted' }, ' (disbands unless ordered)'));
    box.append(done || s.type === '' ? row(done, ...parts) : unfinished(...parts));
  }
}

// ----- Builds and disbands -------------------------------------------------------

function adjustments(app, box, opts) {
  const names = app.names;
  const disabled = !app.canEdit();
  const parsed = app.orders.map(parseOrder);

  if (opts.builds > 0) {
    // Rows from the orders already in, then drafts, then empty rows.
    const fromOrders = parsed
      .filter((o) => o.kind === 'build' || o.kind === 'waive')
      .map((o) => (o.kind === 'waive' ? { type: 'waive' } : { type: o.type === 'A' ? 'army' : 'fleet', at: o.unit }));
    const rows = [];
    for (let i = 0; i < opts.builds; i++) rows.push(drafts.get(`build${i}`) || fromOrders[i] || { type: '' });
    const send = (all) => {
      const lines = all.map((r) => (r.type === 'waive' ? 'Waive' : r.at ? `Build ${r.at}` : null)).filter(Boolean);
      app.submit(lines);
    };
    box.append(el('p', { class: 'muted' }, `You may build ${opts.builds} unit(s) in your free home centers.`));
    if (opts.sites.length === 0) box.append(el('p', { class: 'muted' }, 'All your home centers are occupied or lost, so you cannot build.'));
    rows.forEach((r, i) => {
      const change = (patch) => {
        const next = { ...r, ...patch };
        const complete = next.type === 'waive' || (next.type && next.at) || next.type === '';
        if (complete) {
          for (let j = 0; j < opts.builds; j++) drafts.delete(`build${j}`);
          const all = rows.map((x, j) => (j === i ? next : x));
          send(all.filter((x) => x.type));
        } else {
          drafts.set(`build${i}`, next);
          app.render();
        }
      };
      const taken = rows.filter((x, j) => j !== i && x.at).map((x) => unitProvince(x.at));
      const letter = r.type === 'army' ? 'A' : 'F';
      const choices = opts.sites
        .filter((site) => !taken.includes(site.province))
        .flatMap((site) => site.units.filter((u) => u.startsWith(`${letter} `)))
        .map((u) => [u, names.place(u.split(' ')[1])])
        .sort(byLabel);
      const parts = [select([['army', 'Build an army'], ['fleet', 'Build a fleet'], ['waive', 'Waive this build']], r.type,
        (type) => change({ type, at: undefined }), disabled)];
      if (r.type === 'army' || r.type === 'fleet') parts.push(' in ', select(choices, r.at, (at) => change({ at }), disabled));
      box.append(row(r.type === 'waive' || !!r.at, ...parts));
    });
  }

  if (opts.disbands > 0) {
    const chosen = parsed.filter((o) => o.kind === 'disband').map((o) => o.unit);
    box.append(el('p', { class: 'muted' }, `You must disband ${opts.disbands} unit(s). If you don't choose, the ones farthest from home go.`));
    for (let i = 0; i < opts.disbands; i++) {
      const value = chosen[i];
      const others = chosen.filter((_, j) => j !== i);
      const choices = opts.units.filter((u) => !others.includes(u)).map((u) => [u, `the ${names.unit(u)}`]).sort(byLabel);
      const change = (unit) => {
        const all = chosen.slice();
        all[i] = unit;
        app.submit(all.filter(Boolean).map((u) => `Disband ${u}`));
      };
      box.append(row(!!value, 'Disband ', select(choices, value, change, disabled)));
    }
  }
}
