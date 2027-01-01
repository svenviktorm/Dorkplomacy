// The map: the variant's blank SVG inline in the page (so its province
// shapes can be clicked), with the server-drawn order layer on top.

import { api, el } from './api.js';

const SVG_NS = 'http://www.w3.org/2000/svg';

function svgEl(tag, attrs = {}) {
  const node = document.createElementNS(SVG_NS, tag);
  for (const [k, v] of Object.entries(attrs)) node.setAttribute(k, v);
  return node;
}

export class MapView {
  constructor(host, gameId) {
    this.host = host;
    this.gameId = gameId;
    this.zoom = 1;
    this.onclick = null; // (where, button, event) => void
  }

  /** Loads the blank map. `view` is the game view from the server. */
  async load(view) {
    this.view = view;
    this.radius = view.unit_radius || 20;
    this.byKey = new Map(view.territories.map((t) => [t.key.toLowerCase(), t]));
    this.byPlace = new Map(view.territories.map((t) => [t.place, t]));
    this.provinces = view.territories.filter((t) => !t.coast && t.x != null);

    const text = await api(`/api/games/${encodeURIComponent(this.gameId)}/base.svg`);
    this.inner = el('div', { class: 'map-inner' });
    this.inner.innerHTML = text;
    this.svg = this.inner.querySelector('svg');
    if (!this.svg.getAttribute('viewBox')) {
      const w = parseFloat(this.svg.getAttribute('width'));
      const h = parseFloat(this.svg.getAttribute('height'));
      if (w && h) this.svg.setAttribute('viewBox', `0 0 ${w} ${h}`);
    }
    this.svg.removeAttribute('width');
    this.svg.removeAttribute('height');
    // Province shapes: the server marks them data-territory="KEY" (a
    // province may be drawn in several pieces).
    this.shapes = new Map();
    for (const node of this.svg.querySelectorAll('[data-territory]')) {
      const key = node.getAttribute('data-territory').toLowerCase();
      if (!this.byKey.has(key)) continue;
      if (!this.shapes.has(key)) this.shapes.set(key, []);
      this.shapes.get(key).push(node);
    }
    this.highlights = svgEl('g', { id: 'dork-highlights' });
    this.svg.append(this.highlights);
    this.svg.addEventListener('click', (e) => this.clicked(e, 'left'));
    this.svg.addEventListener('contextmenu', (e) => {
      e.preventDefault();
      this.clicked(e, 'right');
    });
    this.image = el('img', { class: 'hidden', alt: 'Map of an earlier phase' });
    this.host.replaceChildren(this.inner, this.image);
    this.applyZoom();
  }

  /** Replaces the order layer with SVG markup from the server. */
  setOverlay(markup) {
    this.svg.querySelector('#dork-overlay')?.remove();
    const doc = new DOMParser().parseFromString(`<svg xmlns="${SVG_NS}">${markup}</svg>`, 'image/svg+xml');
    const g = doc.documentElement.firstElementChild;
    if (g) this.svg.insertBefore(document.importNode(g, true), this.highlights);
  }

  /** Shows a stored map of an earlier phase instead of the live one. */
  showPhase(n) {
    if (!n) {
      this.image.classList.add('hidden');
      this.inner.classList.remove('hidden');
      return;
    }
    this.image.src = `/api/games/${encodeURIComponent(this.gameId)}/phases/${n}/map.svg`;
    this.inner.classList.add('hidden');
    this.image.classList.remove('hidden');
  }

  zoomBy(factor) {
    this.zoom = Math.min(4, Math.max(1, this.zoom * factor));
    this.applyZoom();
  }

  applyZoom() {
    const width = `${Math.round(this.zoom * 100)}%`;
    this.inner.style.width = width;
    this.image.style.width = width;
  }

  // ----- Clicks ---------------------------------------------------------------

  clicked(e, button) {
    if (!this.onclick) return;
    const where = this.locate(e);
    this.onclick(where, button, e);
  }

  /**
   * What was clicked: { place, province, unit, dislodged }. Clicking anywhere
   * in a province counts as clicking the unit in it (much easier than hitting
   * the little symbol, above all with a finger): `unit` is the unit standing
   * there ("A Par") and `dislodged` the one waiting to retreat from there,
   * or null. Clicks that miss every shape go to the nearest territory.
   */
  locate(e) {
    const where = this.territoryAt(e);
    return where && { ...where, ...this.unitsIn(where.province) };
  }

  /** The units in a province, read from the order layer. */
  unitsIn(province) {
    const found = { unit: null, dislodged: null };
    for (const node of this.svg.querySelectorAll('#dork-units .unit:not(.built)')) {
      if (node.dataset.province !== province) continue;
      const unit = `${node.dataset.type} ${node.dataset.loc}`;
      if (node.classList.contains('retreating')) found.dislodged = unit;
      else found.unit = unit;
    }
    return found;
  }

  /** The territory clicked: { place, province }. */
  territoryAt(e) {
    const unitEl = e.target.closest && e.target.closest('.unit');
    if (unitEl) return { place: unitEl.dataset.loc, province: unitEl.dataset.province };
    for (let node = e.target; node && node !== this.svg; node = node.parentNode) {
      if (!node.getAttribute) continue;
      for (const key of [node.getAttribute('data-territory'), node.getAttribute('data-sc'), node.id]) {
        const t = key && this.byKey.get(key.toLowerCase());
        if (t) return { place: t.place, province: t.province };
      }
    }
    const p = this.toMap(e);
    let best = null;
    let bestDistance = Infinity;
    for (const t of this.provinces) {
      const d = (t.x - p.x) ** 2 + (t.y - p.y) ** 2;
      if (d < bestDistance) {
        bestDistance = d;
        best = t;
      }
    }
    return best ? { place: best.place, province: best.province } : null;
  }

  toMap(e) {
    const pt = this.svg.createSVGPoint();
    pt.x = e.clientX;
    pt.y = e.clientY;
    return pt.matrixTransform(this.svg.getScreenCTM().inverse());
  }

  // ----- Highlights -------------------------------------------------------------

  clearHighlights() {
    this.highlights.replaceChildren();
    for (const node of this.svg.querySelectorAll('.dork-hl, .dork-sel')) node.classList.remove('dork-hl', 'dork-sel');
  }

  /** Rings the given places ("Bur", "Spa/nc"); kind "target" or "selected". */
  highlight(places, kind = 'target') {
    for (const place of places) {
      const t = this.byPlace.get(place) || this.byPlace.get(place.split('/')[0]);
      if (!t || t.x == null) continue;
      const selected = kind === 'selected';
      // Provinces with a shape light up their outline; rings are for the
      // rest (and for the selected unit).
      const shapes = this.shapes.get(t.key.toLowerCase()) || this.shapes.get(place.split('/')[0].toLowerCase()) || [];
      if (shapes.length) {
        for (const shape of shapes) shape.classList.add(selected ? 'dork-sel' : 'dork-hl');
        if (!selected) continue;
      }
      this.highlights.append(svgEl('circle', {
        cx: t.x,
        cy: t.y,
        r: this.radius * (selected ? 1.3 : 1.6),
        fill: selected ? 'none' : 'rgba(255, 212, 0, 0.25)',
        stroke: selected ? '#fff' : '#ffd400',
        'stroke-width': this.radius * 0.2,
        'stroke-dasharray': selected ? `${this.radius * 0.3} ${this.radius * 0.2}` : 'none',
      }));
    }
  }

  /** A little menu at the mouse. Resolves to the chosen value, or null. */
  choose(e, title, choices) {
    return new Promise((resolve) => {
      this.closePopup?.();
      const box = this.host.getBoundingClientRect();
      // Kept inside the map, so it can't open off the edge of a phone screen.
      const left = Math.max(4, Math.min(e.clientX - box.left + 6, box.width - 170));
      const popup = el('div', {
        class: 'popup',
        style: {
          left: `${left + this.host.scrollLeft}px`,
          top: `${e.clientY - box.top + this.host.scrollTop + 6}px`,
        },
      });
      const done = (value) => {
        popup.remove();
        document.removeEventListener('keydown', onKey);
        this.closePopup = null;
        resolve(value);
      };
      const onKey = (ev) => ev.key === 'Escape' && done(null);
      document.addEventListener('keydown', onKey);
      popup.append(el('strong', {}, title));
      for (const c of choices) popup.append(el('button', { onclick: () => done(c.value) }, c.label));
      popup.append(el('button', { onclick: () => done(null) }, 'Cancel'));
      this.closePopup = () => done(null);
      this.host.append(popup);
    });
  }
}
