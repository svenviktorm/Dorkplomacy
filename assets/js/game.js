// The game page. All three ways of ordering (text, menus, clicking the map)
// work on the same thing: the list of orders the server has for a power.
// Every change sends the whole list back, and the server answers with what
// it accepted and a new order layer for the map.
//
// In a sandbox the owner orders for every power (app.power is the one being
// ordered for), processes phases when they like, goes back to earlier
// phases and can set up the board by hand (editor.js).

import { api, el, swatch, whoami } from './api.js';
import { MapView } from './map.js';
import { Names, parseOrder } from './orders.js';
import * as textTab from './orders-text.js';
import * as menusTab from './orders-menus.js';
import * as clickTab from './orders-click.js';
import * as editor from './editor.js';
import { discordChannels, gameNotifyForm, saveNotify, settingsForm } from './settings.js';

const $ = (id) => document.getElementById(id);
const TABS = { text: textTab, menus: menusTab, click: clickTab };

function stored(key) {
  try {
    return localStorage.getItem(key);
  } catch {
    return null;
  }
}

function store(key, value) {
  try {
    localStorage.setItem(key, value);
  } catch {
    // Not remembered; fine.
  }
}

export const app = {
  id: new URLSearchParams(location.search).get('id'),
  me: null,
  view: null,
  names: null,
  map: null,
  /** The power being ordered for: your own, or the one picked in a sandbox. */
  power: null,
  orders: [],
  ready: false,
  options: null,
  /** In a sandbox you own: every power's { orders, options }. */
  all: null,
  /** Setting up the board by hand (sandbox). */
  editing: false,
  messages: null,
  tab: TABS[stored('dork-tab')] ? stored('dork-tab') : 'menus',
  /** 0 for the current phase, n for the nth processed phase. */
  showing: 0,

  /** Is this my sandbox (so I order for everyone)? */
  get sandbox() {
    return !!(this.view && this.view.sandbox && this.view.is_gm);
  },

  myPower() {
    return this.view && this.view.powers.find((p) => p.key === this.power);
  },

  /** Can I give orders right now? */
  canOrder() {
    const p = this.myPower();
    return !!(p && this.view.status === 'active' && p.needs_orders && this.showing === 0 && !this.editing);
  },

  canEdit() {
    return this.canOrder() && !this.ready;
  },

  /** Sends the complete list of orders of the power being ordered for. */
  async submit(lines) {
    try {
      const r = await api(`/api/games/${this.id}/orders`, {
        method: 'POST',
        body: { text: lines.filter((l) => l.trim()).join('\n'), power: this.sandbox ? this.power : undefined },
      });
      this.orders = r.orders;
      this.ready = r.ready;
      if (this.all && this.all[this.power]) this.all[this.power].orders = r.orders;
      this.messages = { accepted: r.accepted, errors: r.errors };
      this.map.setOverlay(r.overlay);
    } catch (e) {
      this.messages = { accepted: [], errors: [{ text: '', message: e.message }] };
    }
    this.render();
  },

  /** Replaces the order of one unit (null removes it). */
  setOrder(unit, text) {
    const rest = this.orders.filter((o) => parseOrder(o).unit !== unit);
    if (text) rest.push(text);
    return this.submit(rest);
  },

  async setReady(ready) {
    try {
      const r = await api(`/api/games/${this.id}/ready`, { method: 'POST', body: { ready } });
      await load(r.processed);
    } catch (e) {
      this.messages = { accepted: [], errors: [{ text: '', message: e.message }] };
      this.render();
    }
  },

  /** Sandbox: order for another power. */
  setPower(key) {
    if (!this.all || !this.all[key] || key === this.power) return;
    this.power = key;
    this.orders = this.all[key].orders;
    this.options = this.all[key].options;
    this.messages = null;
    menusTab.reset();
    textTab.reset();
    this.render();
  },

  /** Reloads everything; `newPhase` resets the per-phase drafts. */
  reload(newPhase = false) {
    return load(newPhase);
  },

  render() {
    renderAll();
  },
};

// ----- Loading -------------------------------------------------------------------

async function load(newPhase = false) {
  app.view = await api(`/api/games/${app.id}`);
  app.names = new Names(app.view);
  if (!app.map) {
    app.map = new MapView($('map'), app.id);
    await app.map.load(app.view);
    clickTab.attach(app);
  }
  if (newPhase) {
    app.showing = 0;
    app.messages = null;
    menusTab.reset();
    textTab.reset();
    clickTab.reset(app);
  }
  app.all = null;
  app.options = null;
  app.orders = [];
  app.ready = false;
  if (app.sandbox && app.view.status === 'active') {
    const r = await api(`/api/games/${app.id}/sandbox`);
    app.all = r.powers;
    const needs = (key) => app.view.powers.some((p) => p.key === key && p.needs_orders);
    if (!needs(app.power)) {
      app.power = (app.view.powers.find((p) => p.needs_orders) || app.view.powers.find((p) => !p.neutral) || app.view.powers[0]).key;
    }
    app.orders = app.all[app.power].orders;
    app.options = app.all[app.power].options;
    app.map.setOverlay(r.overlay);
  } else if (app.view.my_power) {
    app.power = app.view.my_power;
    const mine = await api(`/api/games/${app.id}/orders`);
    app.orders = mine.orders;
    app.ready = mine.ready;
    app.map.setOverlay(mine.overlay);
    if (app.view.status === 'active') {
      try {
        app.options = await api(`/api/games/${app.id}/options`);
      } catch {
        app.options = null;
      }
    }
  } else {
    app.power = null;
    app.map.setOverlay(await api(`/api/games/${app.id}/overlay`));
  }
  if (!app.sandbox) app.editing = false;
  if (app.view.is_gm && !app.view.sandbox && app.channels === undefined) app.channels = await discordChannels();
  if (app.me && app.view.my_power && app.notify === undefined) {
    try {
      app.notify = (await api('/api/me/notify')).prefs;
    } catch {
      app.notify = null;
    }
  }
  app.map.showPhase(app.showing);
  renderAll();
}

/** Every 15 seconds, check whether anything changed (others getting ready, the phase being processed). */
async function poll() {
  if (document.hidden || app.sandbox) return;
  try {
    const view = await api(`/api/games/${app.id}`);
    const before = app.view;
    const key = (v) => JSON.stringify([v.phase, v.phases.length, v.status, v.my_power, v.deadline, v.paused, v.settings]);
    if (key(view) !== key(before)) {
      await load(view.phases.length !== before.phases.length);
    } else if (JSON.stringify(view.powers) !== JSON.stringify(before.powers)) {
      app.view = view;
      renderAll();
    }
  } catch {
    // Try again next time.
  }
}

// ----- Rendering ----------------------------------------------------------------

function renderAll() {
  const v = app.view;
  document.title = `${v.name} · Dorkplomacy`;
  $('game-name').textContent = v.name;
  $('phase').textContent = v.status === 'forming' ? 'waiting for players' : v.phase.label;
  renderStatus();
  renderSandbox();
  renderPowers();
  renderPhaseSelect();
  renderOrders();
  editor.renderBar(app, $('edit-bar'));
  clickTab.help(app);
  renderNav();
}

function renderStatus() {
  const v = app.view;
  const box = $('status');
  box.replaceChildren();
  const power = v.my_power && v.powers.find((p) => p.key === v.my_power);
  if (v.status === 'forming') {
    box.append(el('h2', {}, 'Waiting for players'),
      el('p', { class: 'muted' }, `Pick a power in the list below. The game master (${v.gm}) starts the game; powers nobody plays just hold.`));
    if (power) box.append(el('button', { onclick: () => act('leave') }, `Leave (${power.name})`), ' ');
    if (v.is_gm) box.append(el('button', { class: 'primary', onclick: () => act('start') }, 'Start the game'));
    box.append(settingsSummary(v));
    if (v.is_gm) box.append(settingsPanel(v));
  } else if (v.status === 'finished') {
    const winner = v.powers.find((p) => p.key === v.winner);
    box.append(el('h2', {}, 'Game over'), el('p', {}, winner ? `${winner.name} won with ${winner.centers} supply centers.` : 'The game has ended.'));
  } else if (v.sandbox) {
    box.append(el('h2', {}, v.phase.label),
      el('p', { class: 'muted' }, `A sandbox of ${v.gm}'s for trying out tactics: every power's orders are shown. ${v.victory_centers} supply centers win.`));
  } else {
    const early = v.settings.early || v.paused;
    box.append(el('h2', {}, v.phase.label),
      el('p', { class: 'muted' }, `${v.victory_centers} supply centers win. The phase runs ${early ? `when everyone who has orders to give is ready${v.deadline ? ', or at the deadline' : ''}` : 'at the deadline'}.`));
    if (v.deadline) box.append(el('p', {}, el('strong', {}, 'Deadline: '), deadlineText(v.deadline)));
    if (v.paused) {
      box.append(el('p', { class: 'paused' }, el('strong', {}, '⏸️ Paused: '),
        'players sent no orders by the deadline. It goes on when everyone is ready, or when the game master resumes it.'));
      if (v.is_gm) box.append(el('button', { class: 'primary', onclick: () => act('resume') }, 'Resume (new deadline)'), ' ');
    }
    if (v.missing.length && (v.deadline || v.paused)) {
      const names = v.missing.map((k) => v.powers.find((p) => p.key === k)?.name || k);
      box.append(el('p', { class: 'muted' }, `No orders yet from: ${names.join(', ')}.`));
    }
    if (v.is_gm) {
      box.append(el('button', {
        onclick: () => confirm('Process the phase now, without waiting for everyone?') && act('process'),
      }, 'Process now (GM)'), ' ');
    }
    box.append(settingsSummary(v));
    if (v.is_gm) box.append(settingsPanel(v), deadlineControls(v));
    if (app.notify && v.my_power) box.append(myNotifyPanel());
  }
  if (app.me) {
    const what = app.showing ? `the position before ${v.phases[app.showing - 1].label}` : 'this position';
    box.append(el('button', {
      title: `Open ${what} in a new sandbox, where you order for every power`,
      onclick: copyToSandbox,
    }, v.sandbox ? 'Copy to a new sandbox' : app.showing ? 'Try this phase in a sandbox' : 'Try in a sandbox'));
  } else {
    box.append(el('p', {}, el('a', { href: '/' }, 'Log in'), ' to play.'));
  }
  if (v.is_gm) {
    box.append(' ', el('button', { class: 'danger', onclick: deleteGame }, v.sandbox ? 'Delete sandbox' : 'Delete game'));
  }
}

/** The GM deletes the game for everyone. */
async function deleteGame() {
  const v = app.view;
  const what = v.sandbox ? 'this sandbox' : `"${v.name}" for every player`;
  if (!confirm(`Delete ${what}? It disappears from the website and the Discord bot.`)) return;
  try {
    await api(`/api/games/${app.id}`, { method: 'DELETE' });
    location.href = '/';
  } catch (e) {
    alert(e.message);
  }
}

/** "Tue 2 Dec, 18:00 (in 5 hours)", in the viewer's time zone. */
function deadlineText(time) {
  const date = new Date(time * 1000);
  const left = time - Date.now() / 1000;
  const hours = Math.abs(left) / 3600;
  const amount = hours >= 48 ? `${Math.round(hours / 24)} days` : hours >= 1 ? `${Math.round(hours)} hours` : `${Math.max(1, Math.round(hours * 60))} minutes`;
  const when = date.toLocaleString(undefined, { weekday: 'short', day: 'numeric', month: 'short', hour: '2-digit', minute: '2-digit' });
  return `${when} (${left >= 0 ? `in ${amount}` : `${amount} ago`})`;
}

/** The game's settings in words, for everyone. */
function settingsSummary(v) {
  return el('details', {}, el('summary', { class: 'muted' }, 'Game settings'),
    el('ul', { class: 'muted' }, v.settings_text.map((t) => el('li', {}, t))));
}

/**
 * Panels with forms are kept between renders (renders happen often), so
 * what the user is typing isn't lost; they are rebuilt when what they show changes.
 */
const panels = new Map();
function kept(name, key, build) {
  const old = panels.get(name);
  if (old && old.key === key) return old.node;
  const node = build();
  panels.set(name, { key, node });
  return node;
}

/** The GM changes the settings, before or during the game. */
function settingsPanel(v) {
  return kept('settings', JSON.stringify([v.settings, app.channels]), () => {
    const form = settingsForm(v.settings, app.channels || []);
    return el('details', {}, el('summary', {}, 'Change the settings (GM)'),
      form.node,
      el('button', { class: 'primary', onclick: () => act('settings', form.value()) }, 'Save settings'));
  });
}

/** The GM moves this phase's deadline. */
function deadlineControls(v) {
  return kept('deadline', String(v.deadline), () => {
    const left = v.deadline ? Math.max(0, v.deadline - Date.now() / 1000) : 0;
    const input = el('input', { type: 'number', min: 0.1, step: 'any', value: left ? String(Math.round(left / 360) / 10) : '', placeholder: 'hours', style: { width: '6rem' } });
    const set = (h) => act('deadline', { hours: h });
    return el('details', {},
      el('summary', {}, 'This phase’s deadline (GM)'),
      el('p', { class: 'muted' }, 'At the deadline the phase is processed (or, for players who sent no orders, as the settings say).'),
      el('div', { class: 'button-row' }, 'This phase ends in', input, 'hours',
        el('button', { onclick: () => input.value && set(Number(input.value)) }, 'Set'),
        el('button', { onclick: () => set(null) }, 'None')));
  });
}

/** The player's notifications for this game. */
function myNotifyPanel() {
  return kept('notify', JSON.stringify(app.notify), () => el('details', {},
    el('summary', { class: 'muted' }, 'My notifications for this game'),
    gameNotifyForm(app.notify, app.id, async (prefs) => {
      app.notify = (await saveNotify(prefs)).prefs;
      renderAll();
    }),
    el('p', { class: 'muted' }, el('a', { href: '/' }, 'All my notification settings'))));
}

async function copyToSandbox() {
  const v = app.view;
  const label = app.showing ? v.phases[app.showing - 1].label : v.phase.label;
  try {
    const { id } = await api('/api/games', {
      method: 'POST',
      body: {
        name: `${v.name} – ${label}`.slice(0, 60),
        sandbox: true,
        from: { game: app.id, phase: app.showing },
      },
    });
    location.href = `/game.html?id=${encodeURIComponent(id)}`;
  } catch (e) {
    alert(e.message);
  }
}

async function act(what, body) {
  try {
    await api(`/api/games/${app.id}/${what}`, { method: 'POST', body });
    await load(what === 'process' || what === 'start' || what === 'rewind' || what === 'position');
  } catch (e) {
    alert(e.message);
  }
}

function renderSandbox() {
  const box = $('sandbox-card');
  const v = app.view;
  box.classList.toggle('hidden', !app.sandbox);
  if (!app.sandbox) return;
  box.replaceChildren();
  const last = v.phases.length;
  const active = v.status === 'active';
  box.append(el('h2', {}, 'Sandbox'),
    el('div', { class: 'button-row' },
      el('button', {
        class: 'primary',
        disabled: !active || app.editing,
        title: 'Adjudicate the orders given so far; units without orders hold',
        onclick: () => act('process'),
      }, 'Process phase ▶'),
      el('button', {
        disabled: last === 0 || app.editing,
        title: last ? `Back to ${v.phases[last - 1].label}, with the orders given then` : 'Nothing processed yet',
        onclick: () => act('rewind', { phase: last }),
      }, '↶ Undo phase'),
      el('button', {
        class: app.editing ? 'active' : '',
        disabled: app.showing !== 0,
        onclick: () => (app.editing ? editor.stop(app) : editor.start(app)),
      }, app.editing ? 'Done editing' : '✎ Edit position')));
}

function renderPowers() {
  const v = app.view;
  const table = $('powers');
  table.replaceChildren();
  for (const p of v.powers) {
    let state = '';
    if (v.status === 'active') {
      if (p.neutral) state = el('span', { class: 'muted', title: 'neutral units always hold' }, 'holds');
      else if (!p.needs_orders) state = el('span', { class: 'muted', title: 'nothing to order' }, '–');
      else if (app.sandbox) {
        const n = app.all?.[p.key]?.orders.length || 0;
        state = el('button', { class: 'link', onclick: () => { app.setPower(p.key); go('orders'); } }, `${n} order${n === 1 ? '' : 's'}`);
      } else if (v.sandbox) state = '';
      else if (!p.player) state = el('span', { class: 'muted', title: 'nobody plays this power: its units hold' }, 'idle');
      else if (p.key !== v.my_power) state = '';
      else if (p.ready) state = el('span', { class: 'ok', title: 'ready' }, '✓ ready');
      else state = el('span', { class: 'muted', title: 'still ordering' }, '…');
    }
    const adj = p.adjustment > 0 ? ` (+${p.adjustment})` : p.adjustment < 0 ? ` (${p.adjustment})` : '';
    const count = (n, one, many) => `${n} ${n === 1 ? one : many}`;
    const canJoin = app.me && !v.sandbox && !v.my_power && !p.player && !p.neutral && v.status !== 'finished';
    table.append(el('tr', { class: p.key === app.power ? 'me' : '' },
      el('td', {}, swatch(p.color), p.name),
      v.sandbox ? null : el('td', { class: 'muted' }, p.neutral ? 'neutral' : p.player || (canJoin
        ? el('button', { onclick: () => act('join', { power: p.key }) }, 'Join')
        : 'open')),
      el('td', { class: 'num', title: 'supply centers' }, `${count(p.centers, 'SC', 'SCs')}${adj}`),
      el('td', { class: 'num' }, count(p.units, 'unit', 'units')),
      el('td', {}, state)));
  }
}

function renderPhaseSelect() {
  const v = app.view;
  const select = $('phase-select');
  select.replaceChildren(
    ...v.phases.map((p, i) => el('option', { value: i + 1 }, `${p.label} (results)`)),
    el('option', { value: 0 }, v.status === 'forming' ? 'Starting position' : `Now: ${v.phase.label}`),
  );
  select.value = String(app.showing);
  $('prev').disabled = app.showing === 1 || v.phases.length === 0;
  $('next').disabled = app.showing === 0;
}

async function showPhase(n) {
  app.showing = n;
  if (n) app.editing = false;
  app.map.showPhase(n);
  clickTab.reset(app);
  renderAll();
  const card = $('results-card');
  if (!n) {
    card.classList.add('hidden');
    return;
  }
  const details = await api(`/api/games/${app.id}/phases/${n}`);
  $('results-title').textContent = `Results: ${details.label}`;
  const actions = $('results-actions');
  actions.replaceChildren();
  if (app.sandbox) {
    actions.append(el('p', {}, el('button', {
      title: 'Forget this phase and everything after it, and give orders again (the ones given then are kept)',
      onclick: () => confirm(`Go back to ${details.label}? Later phases are forgotten.`) && act('rewind', { phase: n }),
    }, `↶ Go back to ${details.label}`)));
  }
  const names = new Map(app.view.powers.map((p) => [p.key, p]));
  const table = $('results');
  table.replaceChildren();
  let current = null;
  for (const r of details.results) {
    if (r.power !== current) {
      current = r.power;
      const p = names.get(r.power);
      table.append(el('tr', { class: 'power' }, el('td', { colspan: 2 }, swatch(p?.color), p?.name || r.power)));
    }
    const failed = /^(bounced|cut|void|no convoy)/.test(r.result);
    const nmr = r.result.startsWith('NMR');
    table.append(el('tr', {}, el('td', {}, r.order),
      el('td', { class: failed ? 'failed' : nmr ? 'nmr' : 'muted', title: nmr ? 'no moves received: no order was given' : null }, r.result)));
  }
  $('results-text').textContent = details.orders;
  card.classList.remove('hidden');
}

/** Is there an orders card to show? */
function ordering() {
  return !!(app.myPower() && app.view.status === 'active' && app.showing === 0 && !app.editing);
}

function renderOrders() {
  const card = $('orders-card');
  const power = app.myPower();
  if (!ordering()) {
    card.classList.add('hidden');
    return;
  }
  card.classList.remove('hidden');
  $('orders-title').replaceChildren(app.sandbox ? 'Orders for ' : 'Your orders',
    app.sandbox ? el('span', {}, swatch(power.color), power.name) : '');
  renderPowerChips();
  for (const b of $('tabs').querySelectorAll('button')) b.classList.toggle('active', b.dataset.tab === app.tab);
  const body = $('tab-body');
  body.replaceChildren();
  if (!power.needs_orders) {
    body.append(el('p', { class: 'muted' }, app.sandbox
      ? `${power.name} has nothing to order this phase.`
      : 'You have nothing to order this phase.'));
  } else {
    TABS[app.tab].render(app, body);
  }

  const messages = $('messages');
  messages.replaceChildren();
  if (app.messages) {
    for (const e of app.messages.errors) {
      messages.append(el('div', { class: 'bad' }, e.text ? `✗ ${e.text}: ${e.message}` : `✗ ${e.message}`));
    }
  }

  const bar = $('ready-bar');
  bar.replaceChildren();
  if (app.sandbox) {
    const given = Object.values(app.all || {}).reduce((n, p) => n + p.orders.length, 0);
    bar.append(el('span', { class: 'muted' }, `${given} order(s) in for all powers. Units without orders hold.`));
  } else if (power.needs_orders) {
    bar.append(app.ready
      ? el('button', { onclick: () => app.setReady(false) }, 'Not ready (change orders)')
      : el('button', { class: 'primary', onclick: () => app.setReady(true) }, 'Ready'));
    bar.append(el('span', { class: 'muted' }, app.ready
      ? 'Your orders are final. Waiting for the others.'
      : `${app.orders.length} order(s) in. Units without orders hold.`));
  }
}

/** Sandbox: which power to order for (clicking a unit on the map switches too). */
function renderPowerChips() {
  const box = $('power-chips');
  box.replaceChildren();
  if (!app.sandbox || !app.all) return;
  for (const p of app.view.powers.filter((x) => x.needs_orders)) {
    const n = app.all[p.key]?.orders.length || 0;
    box.append(el('button', {
      class: `chip${p.key === app.power ? ' active' : ''}`,
      title: `Order for ${p.name}`,
      onclick: () => app.setPower(p.key),
    }, swatch(p.color), p.name, n ? el('span', { class: 'count' }, String(n)) : null));
  }
}

// ----- Phones: one part of the page at a time --------------------------------------

function go(view) {
  if (document.body.dataset.view === view) return;
  document.body.dataset.view = view;
  renderNav();
  if (matchMedia('(max-width: 700px)').matches) window.scrollTo(0, 0);
}

function renderNav() {
  const hasOrders = ordering() || app.sandbox;
  if (!hasOrders && document.body.dataset.view === 'orders') document.body.dataset.view = 'map';
  for (const b of $('mobile-nav').querySelectorAll('button')) {
    b.classList.toggle('active', b.dataset.go === document.body.dataset.view);
    if (b.dataset.go === 'orders') {
      b.classList.toggle('hidden', !hasOrders);
      const n = app.sandbox ? Object.values(app.all || {}).reduce((s, p) => s + p.orders.length, 0) : app.orders.length;
      b.textContent = n ? `Orders (${n})` : 'Orders';
    }
  }
}

// ----- Start ----------------------------------------------------------------------

async function main() {
  if (!app.id) {
    location.href = '/';
    return;
  }
  app.me = await whoami();
  const user = $('user');
  user.replaceChildren(app.me
    ? el('span', { class: 'muted' }, app.me)
    : el('a', { href: '/' }, 'Log in'));

  for (const b of $('tabs').querySelectorAll('button')) {
    b.addEventListener('click', () => {
      app.tab = b.dataset.tab;
      store('dork-tab', app.tab);
      renderAll();
    });
  }
  for (const b of $('mobile-nav').querySelectorAll('button')) {
    b.addEventListener('click', () => go(b.dataset.go));
  }
  $('phase-select').addEventListener('change', (e) => showPhase(Number(e.target.value)));
  $('prev').addEventListener('click', () => showPhase(app.showing === 0 ? app.view.phases.length : app.showing - 1));
  $('next').addEventListener('click', () => showPhase(app.showing >= app.view.phases.length ? 0 : app.showing + 1));
  $('zoom-in').addEventListener('click', () => app.map.zoomBy(1.4));
  $('zoom-out').addEventListener('click', () => app.map.zoomBy(1 / 1.4));

  await load();
  setInterval(poll, 15000);
}

main().catch((e) => {
  document.querySelector('main').replaceChildren(el('p', { class: 'error' }, e.message));
});
