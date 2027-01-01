// Forms for a game's settings (the game master's) and for how the Discord
// bot tells a player things (each player's own).

import { api, el } from './api.js';

const DAYS = ['Mon', 'Tue', 'Wed', 'Thu', 'Fri', 'Sat', 'Sun'];
const HOUR = 3600;

/** Seconds as hours for an input ("1.5"); '' for none. */
const hours = (s) => (s ? String(Math.round(s / 360) / 10) : '');
const seconds = (h) => Math.round(Number(h) * HOUR);
/** "24 6 1" (hours) → seconds, longest first. */
const hourList = (text) => text.split(/[\s,]+/).filter(Boolean).map(Number).filter((n) => n > 0)
  .map(seconds).sort((a, b) => b - a);
const hourListText = (list) => list.map(hours).join(' ');

/** The settings a new game gets (as the server's defaults, in the viewer's time zone). */
export function defaultSettings() {
  return {
    schedule: { kind: 'none' },
    min_phase: 12 * HOUR,
    timezone: Intl.DateTimeFormat().resolvedOptions().timeZone || 'UTC',
    missed: { kind: 'process' },
    early: true,
    reminders: [24 * HOUR, 6 * HOUR, HOUR],
    auto_start: false,
  };
}

/** The Discord channels this user can have a game posted in ([] without a bot or a linked account). */
export async function discordChannels() {
  try {
    return await api('/api/discord/channels');
  } catch {
    return [];
  }
}

const field = (label, ...input) => el('label', { class: 'setting' }, el('span', {}, label), ...input);
const number = (value, attrs = {}) => el('input', { type: 'number', min: 0.1, step: 'any', value, style: { width: '5rem' }, ...attrs });
const check = (checked) => el('input', { type: 'checkbox', checked: !!checked });

/**
 * A game's settings as a form. Returns { node, value } where value() reads
 * the settings back. `channels` is from discordChannels().
 */
export function settingsForm(settings, channels) {
  const s = { ...defaultSettings(), ...(settings || {}) };
  const sched = s.schedule || { kind: 'none' };

  // When phases end.
  const kind = el('select', {},
    el('option', { value: 'none' }, 'No deadlines (when everyone is ready)'),
    el('option', { value: 'weekly' }, 'On weekdays at a time'),
    el('option', { value: 'every_days' }, 'Every few days at a time'),
    el('option', { value: 'hours' }, 'A number of hours after each phase starts'));
  kind.value = sched.kind;
  const days = DAYS.map((d, i) => {
    const box = check(sched.kind === 'weekly' ? sched.days.includes(i + 1) : [1, 3, 5].includes(i + 1));
    return { box, node: el('label', { class: 'day' }, box, d) };
  });
  const time = el('input', { type: 'time', value: sched.time || '20:00' });
  const every = number(sched.kind === 'every_days' ? sched.days : 2, { min: 1, max: 30, step: 1 });
  const length = number(sched.kind === 'hours' ? hours(sched.seconds) : 48);
  const tz = el('input', { value: s.timezone, size: 18, list: 'dork-timezones' });
  const zones = el('datalist', { id: 'dork-timezones' },
    (Intl.supportedValuesOf ? Intl.supportedValuesOf('timeZone') : []).map((z) => el('option', { value: z })));
  const min = number(hours(s.min_phase) || '0', { min: 0 });
  const weeklyRow = el('div', { class: 'button-row' }, days.map((d) => d.node));
  const everyRow = field('Every', every, 'days');
  const timeRow = el('div', { class: 'button-row' }, field('at', time), field('time zone', tz, zones));
  const minRow = field('A phase gets at least', min, 'hours (otherwise it ends at the time after)');
  const hoursRow = field('Each phase gets', length, 'hours');

  const shortOn = check(s.short_phases);
  const short = number(hours(s.short_phases) || '12');
  const shortRow = field('', shortOn, 'Retreats and builds get their own deadline:', short, 'hours');

  // Missing orders.
  const missed = el('select', {},
    el('option', { value: 'process' }, 'run the phase anyway (their units hold)'),
    el('option', { value: 'extend' }, 'move the deadline'),
    el('option', { value: 'pause' }, 'pause until they order or the GM resumes'));
  missed.value = s.missed.kind;
  const grace = number(s.missed.kind === 'extend' ? hours(s.missed.seconds) : 24);
  const times = number(s.missed.kind === 'extend' ? s.missed.times : 1, { min: 1, max: 10, step: 1 });
  const graceRow = field('by', grace, 'hours, up to', times, 'times, then run it');

  const early = check(s.early);
  const reminders = el('input', { value: hourListText(s.reminders), placeholder: 'none', size: 10 });
  const autoStart = check(s.auto_start);

  // The Discord channel.
  const channel = el('select', {}, el('option', { value: '' }, 'none'));
  let guild = null;
  for (const c of channels) {
    if (!guild || guild.label !== c.guild) {
      guild = el('optgroup', { label: c.guild });
      channel.append(guild);
    }
    guild.append(el('option', { value: c.id }, `#${c.name}`));
  }
  if (s.discord_channel && !channels.some((c) => c.id === s.discord_channel)) {
    channel.append(el('option', { value: s.discord_channel }, 'the channel set in Discord'));
  }
  channel.value = s.discord_channel || '';

  const deadlineRows = el('div', {});
  const show = () => {
    const k = kind.value;
    weeklyRow.hidden = k !== 'weekly';
    everyRow.hidden = k !== 'every_days';
    timeRow.hidden = minRow.hidden = !(k === 'weekly' || k === 'every_days');
    hoursRow.hidden = k !== 'hours';
    graceRow.hidden = missed.value !== 'extend';
    short.disabled = !shortOn.checked;
    deadlineRows.hidden = k === 'none' && !shortOn.checked;
  };
  for (const input of [kind, missed, shortOn]) input.addEventListener('change', show);

  deadlineRows.append(
    field('When someone sent no orders by the deadline:', missed), graceRow,
    field('', early, 'Run a phase early once everyone is ready'),
    field('Remind players', reminders, 'hours before the deadline, by Discord DM if they have empty orders (players can choose their own times)'));
  const node = el('div', { class: 'settings stack' },
    field('Phases end:', kind), weeklyRow, everyRow, hoursRow, timeRow, minRow, shortRow,
    deadlineRows,
    field('', autoStart, 'Start by itself when every power has a player'),
    channels.length || s.discord_channel
      ? field('Discord channel for results and maps:', channel)
      : el('p', { class: 'muted' }, 'Link your Discord account to pick a channel for the bot to post in (or use .set channel in Discord).'));
  show();

  const value = () => {
    const at = time.value || '20:00';
    let schedule = { kind: 'none' };
    if (kind.value === 'weekly') schedule = { kind: 'weekly', days: days.flatMap((d, i) => (d.box.checked ? [i + 1] : [])), time: at };
    if (kind.value === 'every_days') schedule = { kind: 'every_days', days: Number(every.value), time: at };
    if (kind.value === 'hours') schedule = { kind: 'hours', seconds: seconds(length.value) };
    const out = {
      schedule,
      min_phase: seconds(min.value || 0),
      timezone: tz.value.trim(),
      missed: missed.value === 'extend'
        ? { kind: 'extend', seconds: seconds(grace.value), times: Number(times.value) }
        : { kind: missed.value },
      early: early.checked,
      reminders: hourList(reminders.value),
      auto_start: autoStart.checked,
    };
    if (shortOn.checked) out.short_phases = seconds(short.value);
    if (channel.value) out.discord_channel = channel.value;
    return out;
  };
  return { node, value };
}

/** Reminder times: '' means "as usual", 'none' or '0' none. */
function remindersInput(list, usual) {
  const input = el('input', {
    value: list === undefined || list === null ? '' : list.length ? hourListText(list) : 'none',
    placeholder: usual,
    size: 10,
  });
  input.read = () => {
    const t = input.value.trim().toLowerCase();
    if (!t) return null;
    if (t === 'none' || t === 'off' || t === '0') return [];
    return hourList(t);
  };
  return input;
}

/** The player's own notification preferences (for every game). */
export function notifyForm(prefs, onSave) {
  const reminders = remindersInput(prefs.reminders, "as each game's settings say");
  const phase = check(prefs.new_phase);
  const alerts = check(prefs.alerts);
  const via = el('select', {},
    el('option', { value: 'channel' }, "mention me in the game's channel"),
    el('option', { value: 'dm' }, 'send me a direct message'),
    el('option', { value: 'both' }, 'both'));
  via.value = prefs.via;
  const error = el('div', { class: 'error' });
  return el('form', {
    class: 'stack settings',
    onsubmit: async (e) => {
      e.preventDefault();
      try {
        error.textContent = '';
        await onSave({ ...prefs, reminders: reminders.read(), new_phase: phase.checked, alerts: alerts.checked, via: via.value });
      } catch (err) {
        error.textContent = err.message;
      }
    },
  },
  field('Remind me', reminders, 'hours before deadlines, by direct message if you have empty orders (e.g. "12 1"; "none" for never)'),
  field('', phase, 'Mention me when a phase begins that I have orders for'),
  field('', alerts, 'Mention me when a deadline moves or a game pauses for missing orders'),
  field('How (except reminders):', via),
  el('button', { class: 'primary' }, 'Save'), error);
}

/** The player's preferences for one game (muting it, or other reminder times). */
export function gameNotifyForm(prefs, gameId, onSave) {
  const mine = (prefs.games && prefs.games[gameId]) || {};
  const muted = check(mine.muted);
  const reminders = remindersInput(mine.reminders, 'as usual');
  const error = el('div', { class: 'error' });
  return el('form', {
    class: 'stack settings',
    onsubmit: async (e) => {
      e.preventDefault();
      const games = { ...(prefs.games || {}) };
      const r = reminders.read();
      if (muted.checked || r !== null) games[gameId] = { muted: muted.checked, reminders: r };
      else delete games[gameId];
      try {
        error.textContent = '';
        await onSave({ ...prefs, games });
      } catch (err) {
        error.textContent = err.message;
      }
    },
  },
  field('', muted, 'Mute this game (no mentions or messages)'),
  field('Reminders here', reminders, 'hours before the deadline'),
  el('button', {}, 'Save'), error);
}

export async function saveNotify(prefs) {
  return api('/api/me/notify', { method: 'POST', body: prefs });
}
