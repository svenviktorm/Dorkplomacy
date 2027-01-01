// Ordering by typing: the whole list of orders in a text box.

import { el } from './api.js';

/** What is typed but not sent yet survives redraws. */
let draft = null;

export function reset() {
  draft = null;
}

export function render(app, box) {
  const area = el('textarea', {
    rows: 10,
    spellcheck: 'false',
    placeholder: 'A Par - Bur\nA Mar S A Par - Bur\nF Bre - Mao',
    disabled: !app.canEdit(),
    oninput: (e) => {
      draft = e.target.value;
    },
  });
  area.value = draft ?? app.orders.join('\n');
  const send = el('button', {
    class: 'primary',
    disabled: !app.canEdit(),
    onclick: () => {
      const text = area.value;
      draft = null;
      app.submit(text.split('\n'));
    },
  }, 'Submit orders');
  const accepted = app.messages && app.messages.accepted.length
    ? el('div', { class: 'messages ok' }, `✓ ${app.messages.accepted.length} order(s) accepted`)
    : null;
  // (append() would write a missing part out as the text "null")
  box.append(...[
    area,
    el('div', { class: 'ready-bar' }, send, el('span', { class: 'muted' }, 'Replaces all your orders.')),
    accepted,
    el('details', {}, el('summary', { class: 'muted' }, 'How to write orders'), el('pre', {}, HELP)),
  ].filter(Boolean));
}

const HELP = `One order per line (or separated by ;).
Hold          A Par H        (or just: A Par)
Move          A Par - Bur    A Lon - Bel via convoy
Support       A Mar S A Par - Bur    F Nth S F Lon
Convoy        F Nth C A Lon - Bel
Retreat       A Mun R Boh    A Mun D
Build         Build A Par    Build F StP/nc    Waive
Disband       Disband A Mun
Full names work too: "Army Paris to Burgundy".
Coasts: Spa/nc, Spa(nc) or Spain north coast.`;
