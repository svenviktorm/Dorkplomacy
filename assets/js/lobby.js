// The front page: log in or register, see your games, create or join one.

import { api, el, whoami } from './api.js';
import { discordChannels, notifyForm, saveNotify, settingsForm } from './settings.js';

const root = document.getElementById('lobby');
const userBox = document.getElementById('user');

async function main() {
  const me = await whoami();
  userBox.replaceChildren();
  if (!me) {
    root.replaceChildren(loginForms());
    return;
  }
  userBox.append(
    el('span', { class: 'muted' }, 'Logged in as '), el('strong', {}, me), ' ',
    el('button', { onclick: logout }, 'Log out'),
  );
  const [games, variants, details, notify] = await Promise.all([
    api('/api/games'), api('/api/variants'), api('/api/me'), api('/api/me/notify')]);
  const channels = details.discord ? await discordChannels() : [];
  const real = games.filter((g) => !g.sandbox);
  const mine = real.filter((g) => g.my_power || g.gm === me);
  const open = real.filter((g) => !g.my_power && g.status !== 'finished' && g.open_powers.length > 0);
  const sandboxes = games.filter((g) => g.sandbox && g.gm === me);

  root.replaceChildren(
    el('section', { class: 'card' }, el('h2', {}, 'Your games'), gameList(mine, 'You are not in any game yet.')),
    details.discord_prefix ? discordCard(details) : null,
    details.discord_prefix ? notifyCard(notify) : null,
    el('section', { class: 'card' }, el('h2', {}, 'Games with open powers'), gameList(open, 'No open games.')),
    el('div', { class: 'forms' },
      el('section', { class: 'card' }, el('h2', {}, 'New game'), createForm(variants, false, channels)),
      el('section', { class: 'card' }, el('h2', {}, 'New sandbox'),
        el('p', { class: 'muted' }, 'Try out tactics on your own: you order for every power, process when you like, undo phases and set up any position. (A game’s page can also copy its position into a sandbox.)'),
        createForm(variants, true))),
    el('section', { class: 'card' }, el('h2', {}, 'Your sandboxes'), gameList(sandboxes, 'No sandboxes yet.')),
  );
}

/** Linking a Discord account, when the server has a bot. */
function discordCard({ discord, discord_prefix: p }) {
  const card = el('section', { class: 'card' }, el('h2', {}, 'Discord'));
  if (discord) {
    card.append(el('p', {}, 'Your Discord account is linked: you can also send your orders to the bot in a DM (',
      el('code', {}, `${p}help`), ' lists its commands).'));
    return card;
  }
  const text = el('p', { class: 'muted' }, 'Link your Discord account to play from Discord too: order by messaging the bot, and get pinged when your orders are needed.');
  const button = el('button', {
    onclick: async () => {
      try {
        const { code } = await api('/api/discord/link', { method: 'POST' });
        text.replaceChildren('Within 15 minutes, send the bot this message (a DM works): ', el('code', {}, `${p}link ${code}`));
        button.remove();
      } catch (e) {
        text.textContent = e.message;
      }
    },
  }, 'Link Discord');
  card.append(text, button);
  return card;
}

function gameList(games, empty) {
  if (games.length === 0) return el('p', { class: 'muted' }, empty);
  return el('ul', { class: 'game-list' }, games.map((g) => el('li', {},
    el('a', { class: 'name', href: `/game.html?id=${encodeURIComponent(g.id)}` }, g.name),
    el('span', { class: 'muted' }, `${g.variant_name} · ${g.status === 'forming' ? 'waiting for players' : g.phase}`),
    g.my_power ? el('span', { class: 'pill' }, g.my_power) : null,
    g.waiting_on_me ? el('span', { class: 'pill todo' }, 'orders needed') : null,
    g.status === 'finished' ? el('span', { class: 'pill' }, 'finished') : null,
    g.sandbox ? null : el('span', { class: 'muted' }, `GM ${g.gm}`),
  )));
}

/** How the Discord bot tells you things. */
function notifyCard({ prefs, text }) {
  const summary = el('ul', { class: 'muted' }, text.map((t) => el('li', {}, t)));
  return el('section', { class: 'card' },
    el('h2', {}, 'Notifications'),
    summary,
    el('details', {}, el('summary', {}, 'Change'),
      notifyForm(prefs, async (p) => {
        const r = await saveNotify(p);
        summary.replaceChildren(...r.text.map((t) => el('li', {}, t)));
      })));
}

function createForm(variants, sandbox, channels = []) {
  const error = el('div', { class: 'error' });
  const settings = sandbox ? null : settingsForm(null, channels);
  const name = el('input', { name: 'name', placeholder: sandbox ? 'Sandbox name' : 'Game name', required: true, maxlength: 60 });
  const variant = el('select', { name: 'variant' }, variants.map((v) =>
    el('option', { value: v.id }, `${v.name} (${v.powers.length} powers${v.has_map ? '' : ', schematic map'})`)));
  return el('form', {
    class: 'stack',
    onsubmit: async (e) => {
      e.preventDefault();
      try {
        const body = { name: name.value, variant: variant.value, sandbox };
        if (settings) body.settings = settings.value();
        const { id } = await api('/api/games', { method: 'POST', body });
        location.href = `/game.html?id=${encodeURIComponent(id)}`;
      } catch (err) {
        error.textContent = err.message;
      }
    },
  }, name, variant,
  settings ? el('details', {}, el('summary', {}, 'Settings: deadlines, missing orders, Discord channel'), settings.node) : null,
  el('button', { class: 'primary' }, sandbox ? 'Create sandbox' : 'Create game (you will be its game master)'), error);
}

function loginForms() {
  const form = (title, button, path, isNew) => {
    const error = el('div', { class: 'error' });
    const username = el('input', { placeholder: 'User name', autocomplete: 'username', required: true });
    const password = el('input', {
      type: 'password', placeholder: 'Password', required: true,
      autocomplete: isNew ? 'new-password' : 'current-password',
    });
    return el('form', {
      class: 'card',
      onsubmit: async (e) => {
        e.preventDefault();
        try {
          await api(path, {
            method: 'POST',
            body: { username: username.value, password: password.value },
          });
          main();
        } catch (err) {
          error.textContent = err.message;
        }
      },
    }, el('h2', {}, title), username, password, el('button', { class: 'primary' }, button), error);
  };
  return el('div', { class: 'forms' },
    form('Log in', 'Log in', '/api/login', false),
    form('Register', 'Create account', '/api/register', true));
}

async function logout() {
  await api('/api/logout', { method: 'POST' });
  main();
}

main().catch((e) => root.replaceChildren(el('p', { class: 'error' }, e.message)));
