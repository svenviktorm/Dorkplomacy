// Orders in standard notation, as the server writes them:
//   "A Par H", "A Par - Bur", "A Par - Bel via convoy", "A Mar S A Par - Bur",
//   "F Bre S A Par", "F Nth C A Lon - Bel", "A Mun R Boh", "A Mun D",
//   "Build F StP/nc", "Disband A Mun", "Waive".

/** "Spa/nc" -> "Spa" */
export const province = (place) => place.split('/')[0];

/** "F Spa/nc" -> "Spa" */
export const unitProvince = (unit) => province(unit.split(' ')[1]);

/** "F Spa/nc" -> "Spa/nc" */
export const unitPlace = (unit) => unit.split(' ')[1];

export function parseOrder(text) {
  let m;
  if ((m = text.match(/^Build ([AF]) (\S+)$/))) {
    return { kind: 'build', unit: `${m[1]} ${m[2]}`, type: m[1], place: m[2] };
  }
  if ((m = text.match(/^Disband ([AF] \S+)$/))) return { kind: 'disband', unit: m[1] };
  if (text === 'Waive') return { kind: 'waive' };
  if ((m = text.match(/^([AF] \S+) (.*)$/))) {
    const unit = m[1];
    const rest = m[2];
    if (rest === 'H') return { kind: 'hold', unit };
    if (rest === 'D') return { kind: 'disband', unit };
    if ((m = rest.match(/^R (\S+)$/))) return { kind: 'retreat', unit, to: m[1] };
    if ((m = rest.match(/^- (\S+)( via convoy)?$/))) return { kind: 'move', unit, to: m[1], viaConvoy: !!m[2] };
    if ((m = rest.match(/^S ((?:[AF] )?\S+) - (\S+)$/))) return { kind: 'support', unit, target: m[1], to: m[2] };
    if ((m = rest.match(/^S ((?:[AF] )?\S+)$/))) return { kind: 'support', unit, target: m[1] };
    if ((m = rest.match(/^C ((?:[AF] )?\S+) - (\S+)$/))) return { kind: 'convoy', unit, target: m[1], to: m[2] };
  }
  return { kind: 'unknown', text };
}

/** Writes an order back as text. `phase` is the phase kind ("Retreat" etc.). */
export function orderText(o, phase) {
  switch (o.kind) {
    case 'hold': return `${o.unit} H`;
    case 'move': return `${o.unit} - ${o.to}${o.viaConvoy ? ' via convoy' : ''}`;
    case 'support': return o.to ? `${o.unit} S ${o.target} - ${o.to}` : `${o.unit} S ${o.target}`;
    case 'convoy': return `${o.unit} C ${o.target} - ${o.to}`;
    case 'retreat': return `${o.unit} R ${o.to}`;
    case 'disband': return phase === 'Retreat' ? `${o.unit} D` : `Disband ${o.unit}`;
    case 'build': return `Build ${o.unit}`;
    case 'waive': return 'Waive';
    default: return o.text || '';
  }
}

/** Names of places and units for people: "Spain (north coast)", "the army in Paris". */
export class Names {
  constructor(view) {
    this.byPlace = new Map();
    for (const t of view.territories) this.byPlace.set(t.place, t);
  }

  place(place) {
    const t = this.byPlace.get(place);
    if (!t) return place;
    if (!t.coast) return t.name;
    const coast = { nc: 'north', sc: 'south', ec: 'east', wc: 'west' }[place.split('/')[1]] || place.split('/')[1];
    return `${t.name} (${coast} coast)`;
  }

  /** "army in Paris" / "fleet in Spain (south coast)" */
  unit(unit) {
    const [type, place] = unit.split(' ');
    return `${type === 'A' ? 'army' : 'fleet'} in ${this.place(place)}`;
  }

  /** "The army at Paris" */
  unitAt(unit) {
    const [type, place] = unit.split(' ');
    return `The ${type === 'A' ? 'army' : 'fleet'} at ${this.place(place)}`;
  }
}
