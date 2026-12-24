/* Site topology: left-to-right tree, banded by building and zone, with root-cause highlighting. */
let expandAll = false, mapBuilding = null;
const W = 224, H = 40, GX = 46, GY = 10, COLLAPSE = 4;
const clip = (s, n) => s.length > n ? s.slice(0, n - 1) + '…' : s;

/* A down device is the likely root cause unless its uplink is also down. */
function analyse(devices) {
  const byId = new Map(devices.map(d => [d.id, {...d, kids: []}]));
  const roots = [];
  for (const d of byId.values()) (byId.get(d.uplink)?.kids ?? roots).push(d);
  const order = (a, b) => a.area.localeCompare(b.area) || a.name.localeCompare(b.name);
  roots.sort(order);
  byId.forEach(d => d.kids.sort(order));
  for (const d of byId.values()) {
    if (d.status !== 0) continue;
    d.cause = d;
    const seen = new Set([d.id]);
    for (let p = byId.get(d.uplink); p && p.status === 0 && !seen.has(p.id); p = byId.get(p.uplink)) {
      d.cause = p; seen.add(p.id);
    }
  }
  return {byId, roots};
}

function state(d) {
  if (d.status === 0) return d.cause === d ? 'root' : 'hit';
  return ['', 'up', 'warn', 'mnt'][d.status];
}

/* Fold many healthy leaves of one location and type into a single node. */
function fold(d) {
  d.kids.forEach(fold);
  if (expandAll) return;
  const groups = new Map();
  for (const k of d.kids) {
    if (k.status !== 1 || k.kids.length) continue;
    const key = k.area + '|' + k.device_type;
    groups.set(key, [...(groups.get(key) ?? []), k]);
  }
  for (const list of groups.values()) {
    if (list.length < COLLAPSE) continue;
    const at = d.kids.indexOf(list[0]);
    d.kids = d.kids.filter(k => !list.includes(k));
    d.kids.splice(at, 0, {...list[0], id: 'g' + list[0].id, name: `${list.length} × ${list[0].device_type} healthy`, kids: []});
  }
}

function layout(roots) {
  const nodes = [];
  let row = 0, lastBand = null;
  const place = (d, depth) => {
    d.x = 8 + depth * (W + GX);
    nodes.push(d);
    if (d.kids.length) {
      d.kids.forEach(k => place(k, depth + 1));
      d.y = d.kids[0].y;
    } else {
      const band = d.building + ' · ' + d.zone;
      if (band !== lastBand) { row += lastBand === null ? .5 : .8; lastBand = band; }
      d.y = 8 + row++ * (H + GY);
    }
  };
  roots.forEach(r => place(r, 0));
  return nodes;
}

function renderMap(data) {
  const {byId, roots} = analyse(data.devices);
  const all = [...byId.values()];
  const causes = all.filter(d => d.cause === d)
    .map(d => ({d, hit: all.filter(x => x !== d && x.cause === d)}))
    .sort((a, b) => a.d.severity.localeCompare(b.d.severity) || b.hit.length - a.hit.length);

  const unknown = data.stale || data.error || !data.devices.length;
  $('health').innerHTML = unknown ? `${shape('warn')}Status unknown: no current data`
    : causes.length ? `${shape('down')}${causes.length} active problem${causes.length > 1 ? 's' : ''}`
    : `${shape('up')}No devices down`;

  $('problems').innerHTML = table(['Severity', 'Root cause', 'Location', 'Down for', 'Impact', 'Owner / ticket', ''], causes.map(({d, hit}) => {
    const inc = data.incidents.find(i => !i.resolved && i.name === d.name);
    return [
      `<span class="tag ${esc(d.severity)}">${esc(d.severity)}</span>`,
      `${shape('down')}<b>${esc(d.name)}</b>`,
      esc(d.area),
      dur(Math.max(0, data.now - d.since)),
      hit.length ? `<b>+${hit.length} devices</b>` : 'This device only',
      !inc ? '—' : inc.acked ? esc(inc.owner || inc.acked_by) + (inc.snow ? '<br>' + ticketCell(inc) : inc.ticket ? '<br>' + esc(inc.ticket) : '')
        : '<span class="late">Not acknowledged</span>' + (inc.snow ? '<br>' + ticketCell(inc) : ''),
      inc && data.user.role !== 'viewer' ? `<button class="btn" data-inc="${inc.id}">Handle</button>` : ''
    ];
  }), 'No active problems');

  $('topo-source').textContent = data.devices.some(d => d.inferred)
    ? 'Links without a topology file entry are inferred from names: verify them' : 'Links from topology file';

  // One building per TV slide: keep its devices and the uplink path to them.
  const prune = d => { d.kids = d.kids.filter(prune); return d.building === mapBuilding || d.kids.length > 0; };
  const shown = mapBuilding ? roots.filter(prune) : roots;
  shown.forEach(fold);
  const nodes = layout(shown);
  if (!nodes.length) { $('diagram').innerHTML = '<div class="empty">No devices</div>'; return; }
  const width = Math.max(...nodes.map(n => n.x)) + W + 190;
  const height = Math.max(...nodes.map(n => n.y)) + H + 20;

  const bands = new Map();
  for (const n of nodes.filter(n => !n.kids.length)) {
    const key = n.building + ' · ' + n.zone;
    const b = bands.get(key) ?? {top: n.y, bottom: n.y};
    b.top = Math.min(b.top, n.y); b.bottom = Math.max(b.bottom, n.y);
    bands.set(key, b);
  }
  let svg = `<svg width="${width}" height="${height}" viewBox="0 0 ${width} ${height}" role="img" aria-label="Network topology">`;
  for (const [name, b] of bands) {
    svg += `<rect class="band" x="2" y="${b.top - 7}" width="${width - 4}" height="${b.bottom - b.top + H + 14}" rx="6"/>`
      + `<text class="bandname" x="10" y="${b.top - 12}">${esc(name)}</text>`;
  }
  const links = [];
  for (const n of nodes) for (const k of n.kids) {
    const x = n.x + W, mx = x + GX / 2;
    links.push({s: state(k), path: `M${x} ${n.y + H / 2}H${mx}V${k.y + H / 2}H${k.x}`});
  }
  // Draw failed links last so they stay visible.
  links.sort((a, b) => ['root', 'hit'].includes(a.s) - ['root', 'hit'].includes(b.s));
  svg += links.map(l => `<path class="link l-${l.s}" d="${l.path}"/>`).join('');
  for (const n of nodes) {
    const s = state(n);
    const text = n.id.startsWith?.('g') ? n.location : `${n.device_type} · ${n.location} · ${s === 'root' ? 'DOWN (root cause)' : s === 'hit' ? 'DOWN (uplink failed)' : label[n.status]}`;
    svg += `<g class="node n-${s}" transform="translate(${n.x} ${n.y})"><title>${esc(n.name)} · ${esc(n.area)}</title>`
      + `<rect class="box" width="${W}" height="${H}" rx="5"/><rect class="bar" width="6" height="${H}"/>`
      + `<text class="name" x="14" y="17">${esc(clip(n.name, 27))}</text><text class="sub" x="14" y="32">${esc(clip(text, 38))}</text></g>`;
  }
  $('diagram').innerHTML = svg + '</svg>';
}
