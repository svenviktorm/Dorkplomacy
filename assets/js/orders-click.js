// Ordering by clicking the map, in the spirit of ImpDip's .view_gui:
//
//   move     left-click your unit, then the destination
//   hold     left-click your unit, then the unit again (or right-click it)
//   support  left-click your unit, right-click the unit to support, then
//            click where it is going (or the unit itself to support it holding)
//   convoy   right-click your fleet at sea, click the army, then the destination
//   Esc cancels. Places you can click next are highlighted.
//
// "Clicking a unit" means clicking anywhere in its province: the symbol
// itself is small, especially under a finger.
//
// Phones and tablets have no right-click: once a unit is picked, buttons
// under the map do what right-clicking does (hold, support, convoy).
//
// Clicking works whichever tab is open; the Map tab lists your orders. In a
// sandbox, clicking another power's unit switches to ordering for it; while
// the position is being edited, clicks go to the editor instead.

import { el } from './api.js';
import { parseOrder, province, unitProvince, unitPlace } from './orders.js';
import * as editor from './editor.js';

/** What has been clicked so far, or null. */
let sel = null;
let note = null;

export function attach(app) {
  app.map.onclick = (where, button, e) => {
    if (!where) return;
    if (app.editing) {
      editor.click(app, where, e);
      return;
    }
    if (app.sandbox && !sel) claim(app, where);
    if (!app.canEdit() || !app.options) return;
    note = null;
    // The Support button stands in for right-clicking the supported unit.
    if (sel?.picking && where.unit) button = 'right';
    const kind = app.options.kind;
    if (kind === 'movement') movement(app, where, button, e);
    else if (kind === 'retreat') retreat(app, where, button, e);
    else adjustment(app, where, button, e);
    help(app);
  };
  document.addEventListener('keydown', (e) => {
    if (e.key === 'Escape' && sel) reset(app);
  });
}

/** Can the power with these options do something with this click? */
function usable(options, where) {
  if (!options) return false;
  if (options.kind === 'movement') return !!where.unit && options.units.some((u) => u.unit === where.unit);
  if (options.kind === 'retreat') return !!where.dislodged && options.units.some((u) => u.unit === where.dislodged);
  return (options.builds > 0 && options.sites.some((s) => s.province === where.province))
    || (options.disbands > 0 && !!where.unit && options.units.includes(where.unit));
}

/** Sandbox: a click on another power's unit (or home center) switches to it. */
function claim(app, where) {
  if (!app.all || usable(app.options, where)) return;
  const key = Object.keys(app.all).find((k) => usable(app.all[k].options, where));
  if (key) app.setPower(key);
}

export function reset(app) {
  sel = null;
  note = null;
  if (app && app.map) {
    app.map.clearHighlights();
    help(app);
  }
}

function warn(text) {
  note = text;
}

function select(app, state, targets) {
  sel = state;
  app.map.clearHighlights();
  app.map.highlight(targets);
  app.map.highlight([unitPlace(state.unit.unit)], 'selected');
}

function finish(app, unit, text) {
  sel = null;
  app.map.clearHighlights();
  app.setOrder(unit, text);
}

/** Lets the player pick a coast when a fleet could go to several. */
async function pickPlace(app, where, e, candidates) {
  const here = candidates.filter((c) => province(c) === where.province);
  if (here.length <= 1) return here[0] || null;
  if (here.includes(where.place)) return where.place;
  return app.map.choose(e, 'Which coast?', here.map((c) => ({ label: app.names.place(c), value: c })));
}

// ----- Movement ------------------------------------------------------------------

function movement(app, where, button, e) {
  const units = app.options.units;
  const mine = where.unit ? units.find((u) => u.unit === where.unit) : null;
  const names = app.names;

  if (!sel) {
    if (!mine) return warn('Click one of your units (anywhere in its province) first.');
    if (button === 'right') {
      if (Object.keys(mine.convoy).length > 0) {
        const armies = [...new Set(Object.values(mine.convoy).flat())];
        return select(app, { step: 'convoy', unit: mine }, armies.map(unitPlace));
      }
      return finish(app, mine.unit, `${mine.unit} H`);
    }
    return select(app, { step: 'unit', unit: mine }, mine.moves.map((m) => m.to));
  }

  const u = sel.unit;
  if (sel.step === 'unit') {
    if (sel.picking && !where.unit) return warn('Click the unit to support.');
    if (where.unit === u.unit) return finish(app, u.unit, `${u.unit} H`);
    if (button === 'right' && where.unit) {
      const holds = u.support_hold.includes(where.unit);
      const dests = Object.entries(u.support_move).filter(([, list]) => list.includes(where.unit)).map(([d]) => d);
      if (!holds && dests.length === 0) return warn(`The ${names.unit(u.unit)} can't support that unit.`);
      const targets = holds ? [...dests, unitPlace(where.unit)] : dests;
      return select(app, { step: 'support', unit: u, other: where.unit, holds, dests }, targets);
    }
    const canMove = u.moves.some((m) => province(m.to) === where.province);
    if (!canMove) {
      if (mine) return select(app, { step: 'unit', unit: mine }, mine.moves.map((m) => m.to));
      return warn(`The ${names.unit(u.unit)} can't move to ${names.place(where.province)}.`);
    }
    pickPlace(app, where, e, u.moves.map((m) => m.to)).then((to) => {
      if (to) finish(app, u.unit, `${u.unit} - ${to}`);
    });
    return undefined;
  }

  if (sel.step === 'support') {
    if (sel.holds && where.province === unitProvince(sel.other)) return finish(app, u.unit, `${u.unit} S ${sel.other}`);
    if (sel.dests.includes(where.province)) return finish(app, u.unit, `${u.unit} S ${sel.other} - ${where.province}`);
    return warn('Click a highlighted place: where the supported unit is going, or the unit itself to support it holding.');
  }

  if (sel.step === 'convoy') {
    const army = where.unit;
    const dests = army ? Object.entries(u.convoy).filter(([, list]) => list.includes(army)).map(([d]) => d) : [];
    if (dests.length === 0) return warn(`Click an army the ${names.unit(u.unit)} can convoy.`);
    return select(app, { step: 'convoy_to', unit: u, other: army, dests }, dests);
  }

  if (sel.step === 'convoy_to') {
    if (sel.dests.includes(where.province)) return finish(app, u.unit, `${u.unit} C ${sel.other} - ${where.province}`);
    return warn('Click where the army is going.');
  }
  return undefined;
}

// ----- Retreats --------------------------------------------------------------------

function retreat(app, where, button, e) {
  const units = app.options.units;
  const mine = where.dislodged ? units.find((u) => u.unit === where.dislodged) : null;
  if (!sel) {
    if (!mine) return warn('Click one of your dislodged units (drawn with a dashed outline), or its province.');
    if (button === 'right' || mine.retreats.length === 0) return finish(app, mine.unit, `${mine.unit} D`);
    return select(app, { step: 'retreat', unit: mine }, mine.retreats);
  }
  const u = sel.unit;
  if (where.dislodged === u.unit) return finish(app, u.unit, `${u.unit} D`);
  if (!u.retreats.some((r) => province(r) === where.province)) return warn('Click a highlighted place, or the unit again to disband it.');
  pickPlace(app, where, e, u.retreats).then((to) => {
    if (to) finish(app, u.unit, `${u.unit} R ${to}`);
  });
  return undefined;
}

// ----- Builds and disbands -------------------------------------------------------

function adjustment(app, where, button, e) {
  const opts = app.options;
  const parsed = app.orders.map(parseOrder);
  if (opts.builds > 0) {
    const site = opts.sites.find((s) => s.province === where.province);
    if (!site) return warn('Click one of your free home supply centers to build there.');
    const others = app.orders.filter((o) => {
      const p = parseOrder(o);
      return !(p.kind === 'build' && unitProvince(p.unit) === site.province);
    });
    const built = parsed.find((p) => p.kind === 'build' && unitProvince(p.unit) === site.province);
    const choices = site.units.map((u) => ({
      label: `${u.startsWith('A') ? 'Army' : 'Fleet'}${u.includes('/') ? ` (${app.names.place(unitPlace(u)).replace(/^.*\(|\)$/g, '')})` : ''}`,
      value: u,
    }));
    if (built) choices.push({ label: 'No build here', value: '' });
    app.map.choose(e, `Build in ${app.names.place(site.province)}`, choices).then((unit) => {
      if (unit === null) return;
      app.submit(unit ? [...others, `Build ${unit}`] : others);
    });
    return undefined;
  }
  if (opts.disbands > 0) {
    if (!where.unit || !opts.units.includes(where.unit)) return warn('Click one of your units to disband it.');
    const text = `Disband ${where.unit}`;
    const rest = app.orders.filter((o) => o !== text);
    return app.submit(rest.length === app.orders.length ? [...app.orders, text] : rest);
  }
  return undefined;
}

// ----- Help text and the Map tab ------------------------------------------------------

export function help(app) {
  const box = document.getElementById('click-help');
  if (!box) return;
  box.replaceChildren();
  if (!app.canEdit() || !app.options) return;
  const actions = el('div', { class: 'actions' });
  const button = (label, onclick, title) => actions.append(el('button', { onclick, title }, label));
  if (sel) {
    const u = sel.unit;
    if (sel.step === 'unit' && !sel.picking) {
      button('Hold', () => finish(app, u.unit, `${u.unit} H`));
      if (u.support_hold.length || Object.keys(u.support_move).length) {
        button('Support…', () => {
          sel.picking = true;
          note = null;
          help(app);
        }, 'Then click the unit to support (same as right-clicking it)');
      }
      if (Object.keys(u.convoy).length) {
        button('Convoy…', () => {
          const armies = [...new Set(Object.values(u.convoy).flat())];
          select(app, { step: 'convoy', unit: u }, armies.map(unitPlace));
          help(app);
        });
      }
    }
    if (sel.step === 'retreat') button('Disband', () => finish(app, u.unit, `${u.unit} D`));
    button('Cancel', () => reset(app));
  }
  const errors = app.messages?.errors || [];
  if (note) {
    box.append(el('span', { class: 'bad' }, note), actions);
    return;
  }
  if (!sel && errors.length) {
    const e = errors[errors.length - 1];
    box.append(el('span', { class: 'bad' }, e.text ? `✗ ${e.text}: ${e.message}` : `✗ ${e.message}`));
    return;
  }
  const names = app.names;
  const kind = app.options.kind;
  let text;
  if (sel?.picking) {
    text = `The ${names.unit(sel.unit.unit)} supports: click the unit to support.`;
  } else if (sel?.step === 'unit') {
    text = touch()
      ? `The ${names.unit(sel.unit.unit)}: tap where it moves, or a button below.`
      : `The ${names.unit(sel.unit.unit)}: click where to move, click it again to hold, or right-click a unit to support it. Esc cancels.`;
  } else if (sel?.step === 'support') {
    text = `Supporting the ${names.unit(sel.other)}: click where it is going${sel.holds ? ', or the unit itself to support it holding' : ''}.`;
  } else if (sel?.step === 'convoy') {
    text = `The ${names.unit(sel.unit.unit)} convoys: click the army.`;
  } else if (sel?.step === 'convoy_to') {
    text = `Convoying the ${names.unit(sel.other)}: click where it is going.`;
  } else if (sel?.step === 'retreat') {
    text = `The ${names.unit(sel.unit.unit)} retreats: click where to, or the unit again to disband it.`;
  } else if (kind === 'movement') {
    text = touch()
      ? 'Tap a unit to order it, then where it goes; the buttons that appear hold, support or convoy.'
      : 'Click a unit to order it. Right-click: hold (or convoy, for fleets at sea).';
  } else if (kind === 'retreat') {
    text = touch()
      ? 'Tap a dislodged unit, then where it retreats to (or Disband).'
      : 'Click a dislodged unit, then where it retreats to. Right-click it to disband.';
  } else if (app.options.builds > 0) {
    text = 'Click a free home center to build there.';
  } else {
    text = 'Click the units you want to disband.';
  }
  if (app.sandbox && !sel) text += ' Any power\u2019s unit works: you order for everyone.';
  if (touch()) text = text.replace(/\bclick/g, 'tap').replace(/\bClick/g, 'Tap');
  box.append(text, actions);
}

/** A phone or tablet: no mouse, so no right-click either. */
function touch() {
  return matchMedia('(pointer: coarse)').matches;
}

export function render(app, box) {
  box.append(el('p', { class: 'muted' }, 'Order by clicking on the map (this also works from the other tabs):'),
    el('ul', { class: 'muted' },
      el('li', {}, 'Move: click your unit, then where it goes.'),
      el('li', {}, 'Hold: click the unit twice, or right-click it.'),
      el('li', {}, 'Support: click your unit, right-click the unit to support, then click where that unit goes (or the unit itself to support it holding).'),
      el('li', {}, 'Convoy: right-click your fleet at sea, click the army, then where it goes.'),
      el('li', {}, 'No right-click (phones, tablets)? Tap your unit, then use the buttons under the map.')));
  if (app.orders.length === 0) {
    box.append(el('p', { class: 'muted' }, 'No orders yet.'));
    return;
  }
  const disabled = !app.canEdit();
  box.append(el('ul', { class: 'order-list' }, app.orders.map((o) => el('li', {}, o,
    el('button', { title: 'Remove', disabled, onclick: () => app.submit(app.orders.filter((x) => x !== o)) }, '✕')))));
  box.append(el('button', { disabled, onclick: () => app.submit([]) }, 'Remove all'));
}
