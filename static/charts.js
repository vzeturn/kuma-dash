/* Time-series charts, state timeline and per-type KPI cards (plain SVG, no external libraries). */
const PL = 36, PB = 22;
const ZONE_CLASS = {Office: 'z0', Shopfloor: 'z1', 'Server room': 'z2'};
const clock = (t, hours) => new Date(t * 1000).toLocaleString('en-GB', hours > 24
  ? {day: '2-digit', month: '2-digit'} : {hour: '2-digit', minute: '2-digit'});

function lineChart(el, t, lines, digits) {
  if (!el.clientWidth) return; // hidden panel: drawn when it is shown
  const hours = (t.to - t.from) / 3600;
  // Drawn at the real size of its panel so text stays readable and no space is wasted.
  const CW = el.clientWidth - 16;
  const CH = tv.on ? Math.max(100, el.clientHeight - 42) : 190;
  const peak = Math.max(1, ...lines.flatMap(l => l.points.map(p => p[1])));
  const max = digits ? peak * 1.1 : Math.ceil(peak / 4) * 4;
  const x = v => PL + (v - t.from) / (t.to - t.from) * (CW - PL - 8);
  const y = v => 8 + (1 - v / max) * (CH - PB - 8);
  let s = `<svg viewBox="0 0 ${CW} ${CH}" width="100%">`;
  for (let i = 0; i <= 4; i++) {
    const v = max * i / 4;
    s += `<path class="gridline" d="M${PL} ${y(v)}H${CW - 8}"/><text class="axis" x="${PL - 6}" y="${y(v) + 4}" text-anchor="end">${v.toFixed(digits)}</text>`;
    const at = t.from + (t.to - t.from) * i / 4;
    s += `<text class="axis" x="${x(at)}" y="${CH - 6}" text-anchor="${i === 0 ? 'start' : i === 4 ? 'end' : 'middle'}">${clock(at, hours)}</text>`;
  }
  for (const l of lines) {
    let d = '', last = null, run = [];
    const fill = () => {
      if (run.length > 1 && lines.length === 1) s += `<path class="area ${l.cls}" d="M${run[0][0]} ${y(0)}${run.map(p => `L${p[0]} ${p[1]}`).join('')}L${run.at(-1)[0]} ${y(0)}Z"/>`;
      run = [];
    };
    for (const [at, v] of l.points) {
      // Break the line where no data was collected.
      const gap = last === null || at - last > t.step * 2;
      if (gap) fill();
      run.push([x(Math.max(at, t.from)), y(v)]);
      d += `${gap ? 'M' : 'L'}${x(Math.max(at, t.from))} ${y(v)}h1`;
      last = at;
    }
    fill();
    s += `<path class="series ${l.cls}" d="${d}"/>`;
  }
  el.innerHTML = s + '</svg><div class="keys">' + lines.map(l => `<span class="key ${l.cls}">${esc(l.name)}</span>`).join('') + '</div>';
}

function stateTimeline(el, t) {
  if (!el.clientWidth) return;
  if (!t.timeline.length) { el.innerHTML = '<div class="empty">No downtime in this period</div>'; return; }
  const width = el.clientWidth - 16, left = Math.min(210, width * .28);
  const fits = tv.on ? Math.max(1, Math.floor((el.clientHeight - 40) / 24)) : t.timeline.length;
  const rows = t.timeline.slice(0, fits);
  const row = tv.on ? Math.min(60, Math.floor((el.clientHeight - 40) / rows.length)) : 22, h = rows.length * row + 24;
  const x = v => left + (v - t.from) / (t.to - t.from) * (width - left - 90);
  const cls = {0: 'st0', 1: 'st1', 2: 'st2', 3: 'st3', 255: 'stx'};
  let s = `<svg viewBox="0 0 ${width} ${h}" width="100%">`;
  rows.forEach((d, i) => {
    const y = i * row + 4;
    s += `<text class="axis strong" x="8" y="${y + row / 2 + 1}">${esc(d.name)}</text>`;
    for (const [status, a, b] of d.segments) {
      s += `<rect class="${cls[status]}" x="${x(a)}" y="${y}" width="${Math.max(status === 0 ? 2 : .5, x(b) - x(a))}" height="${row - 7}"><title>${esc(d.name)}: ${label[status] ?? 'No data'} for ${dur(b - a)}</title></rect>`;
    }
    s += `<text class="axis" x="${width - 6}" y="${y + row / 2 + 1}" text-anchor="end">${dur(d.downtime)}</text>`;
  });
  const hours = (t.to - t.from) / 3600;
  for (let i = 0; i <= 4; i++) {
    const at = t.from + (t.to - t.from) * i / 4;
    s += `<text class="axis" x="${x(at)}" y="${h - 6}" text-anchor="middle">${clock(at, hours)}</text>`;
  }
  el.innerHTML = s + '</svg>';
}

function typeCards(el, t) {
  const list = [...t.types].sort((a, b) => b.down - a.down || (a.availability ?? 2) - (b.availability ?? 2));
  el.innerHTML = table(['Type', 'Devices', 'Down now', 'Availability', 'Downtime', 'Incidents'], list.map(c => [
    `${shape(c.down ? 'down' : 'up')}<b>${esc(c.type)}</b>`, c.total,
    c.down ? `<span class="late">${c.down}</span>` : '0', pct(c.availability), dur(c.downtime), c.incidents]), 'No devices');
}

/* Devices ranked by downtime, with the number of separate outages in the period. */
function offenders(el, t) {
  const span = t.to - t.from;
  el.innerHTML = table(['Device', 'Outages', 'Downtime', 'Share of period', 'Longest outage'], t.timeline.filter(d => d.downtime > 0).map(d => {
    const out = d.segments.filter(s => s[0] === 0).map(s => s[2] - s[1]);
    return [`<b>${esc(d.name)}</b>`, out.length, dur(d.downtime), (100 * d.downtime / span).toFixed(2) + '%', dur(Math.max(0, ...out))];
  }), 'No downtime in this period');
}

/* One ring segment; r = 15.915 gives a circumference of 100, so lengths are percentages. */
const arc = (cls, from, len) => `<circle class="arc ${cls}" r="15.915" cx="21" cy="21" stroke-dasharray="${len} ${100 - len}" stroke-dashoffset="${25 - from}"/>`;

function statusDonut(el, devices) {
  if (!el.clientWidth || !devices.length) return;
  const parts = [['Up', 1, 'a-up'], ['Down', 0, 'a-down'], ['Pending', 2, 'a-warn'], ['Maintenance', 3, 'a-mnt']]
    .map(([name, status, cls]) => ({name, cls, n: devices.filter(d => d.status === status).length}));
  const h = tv.on ? el.clientHeight - 16 : 180;
  let from = 0, rings = '';
  for (const p of parts) { const len = 100 * p.n / devices.length; rings += arc(p.cls, from, len); from += len; }
  const up = parts[0].n;
  el.innerHTML = `<div class="donut"><svg viewBox="0 0 42 42" width="${Math.min(h, el.clientWidth * .55)}" height="${h}">${rings}<text class="big" x="21" y="22" text-anchor="middle">${Math.round(100 * up / devices.length)}%</text><text class="small" x="21" y="27" text-anchor="middle">${up} of ${devices.length} up</text></svg>`
    + `<ul>${parts.map(p => `<li class="${p.cls}"><span>${p.name}</span><b>${p.n}</b></li>`).join('')}</ul></div>`;
}

function rings(el, t) {
  if (!el.clientWidth || !t.areas.length) return;
  const cols = Math.ceil(t.areas.length / 2) || 1;
  const size = Math.max(60, Math.min((el.clientWidth - 16) / cols - 8, tv.on ? (el.clientHeight - 16) / 2 - 34 : 90));
  el.innerHTML = `<div class="rings">${t.areas.map(a => {
    const v = a.availability;
    return `<figure><svg viewBox="0 0 42 42" width="${size}" height="${size}">${arc('a-track', 0, 100)}${v == null ? '' : arc(v < .99 ? 'a-down' : 'a-ok', 0, 100 * v)}<text class="mid" x="21" y="23.5" text-anchor="middle">${v == null ? '—' : (Math.floor(v * 1000) / 10).toFixed(1)}</text></svg><figcaption>${esc(a.name)}</figcaption></figure>`;
  }).join('')}</div>`;
}

/* Stacked columns: incidents opened in each of the last 24 hours, by severity. */
function openedChart(el, incidents, now) {
  if (!el.clientWidth) return;
  const w = el.clientWidth - 16, h = tv.on ? Math.max(100, el.clientHeight - 42) : 170;
  const sevs = ['P1', 'P2', 'P3', 'P4'], from = now - 86400;
  const bins = Array.from({length: 24}, () => [0, 0, 0, 0]);
  for (const i of incidents) if (i.started > from) bins[Math.min(23, (i.started - from) / 3600 | 0)][Math.max(0, sevs.indexOf(i.severity))]++;
  const max = Math.ceil(Math.max(1, ...bins.map(b => b.reduce((a, c) => a + c, 0))) / 4) * 4;
  const step = (w - 30) / 24, base = h - 20, unit = (base - 8) / max;
  let s = `<svg viewBox="0 0 ${w} ${h}" width="${w}">`;
  for (let i = 0; i <= 4; i++) s += `<path class="gridline" d="M26 ${base - max * i / 4 * unit}H${w}"/><text class="axis" x="20" y="${base - max * i / 4 * unit + 4}" text-anchor="end">${max * i / 4}</text>`;
  bins.forEach((b, i) => {
    let y = base;
    b.forEach((n, k) => { if (n) { y -= n * unit; s += `<rect class="s-${sevs[k]}" x="${28 + i * step}" y="${y}" width="${step - 3}" height="${n * unit}"/>`; } });
    if (i % 6 === 0 || i === 23) s += `<text class="axis" x="${28 + i * step + step / 2}" y="${h - 4}" text-anchor="${i === 23 ? 'end' : 'middle'}">${clock(from + (i + 1) * 3600, 24)}</text>`;
  });
  el.innerHTML = s + '</svg><div class="keys">' + sevs.map(v => `<span class="key s-${v}">${v}</span>`).join('') + '</div>';
}

/* Horizontal bars; <progress> needs no inline style under the content security policy. */
function typeBars(el, t) {
  const list = t.types.filter(c => c.downtime > 0).sort((a, b) => b.downtime - a.downtime);
  el.innerHTML = list.length ? list.map(c => `<div class="bar"><b>${esc(c.type)}</b><progress max="${list[0].downtime}" value="${c.downtime}"></progress><span>${dur(c.downtime)}</span></div>`).join('') : '<div class="empty">No downtime in this period</div>';
}

/* Change against the previous period of equal length; `good` says which direction is an improvement. */
function delta(now, before, good, text) {
  if (now == null || before == null) return 'no earlier data to compare';
  const d = now - before;
  if (Math.abs(d) < 1e-9) return 'unchanged vs previous period';
  return `<em class="${d * good > 0 ? 'better' : 'worse'}">${d > 0 ? '▲' : '▼'} ${text(Math.abs(d))}</em> vs previous period`;
}

function reliability(t) {
  const k = t.kpi.summary;
  const item = (title, value, note, alert) => `<div class="stat ${alert ? 'alert' : ''}"><span>${title}</span><b>${value}</b><small>${note}</small></div>`;
  $('rel').innerHTML = item(`Devices meeting ${+(k.target * 100).toFixed(3)}%`, `${k.meeting} / ${k.measured}`, delta(k.availability, k.previous_availability, 1, v => (v * 100).toFixed(3) + ' pts availability'), k.meeting < k.measured)
    + item('Error budget used', k.budget_used == null ? '—' : Math.round(k.budget_used * 100) + '%', 'of the downtime the target allows', k.budget_used > 1)
    + item('Outages', k.outages, delta(k.outages, k.previous_outages, -1, v => v))
    + item('Mean time between failures', dur(k.mtbf), 'per failing device')
    + item('Mean time to recover', dur(k.mttr), 'per outage')
    + item('Unstable devices', k.flapping, '3 or more outages', k.flapping);
  const list = [...t.kpi.devices];
  const slow = list.filter(d => d.latency != null).sort((a, b) => b.latency - a.latency).slice(0, 20);
  const top = Math.max(1, ...slow.map(d => d.latency));
  $('slow').innerHTML = table(['Device', 'Average', '', 'Peak'], slow.map(d => [`<b>${esc(d.name)}</b>`, d.latency.toFixed(1) + ' ms',
    `<progress max="${top}" value="${d.latency}"></progress>`, d.peak.toFixed(1) + ' ms']), 'No latency data yet');
  const weak = list.filter(d => d.availability != null).sort((a, b) => a.availability - b.availability || b.outages - a.outages).slice(0, 20);
  $('rely').innerHTML = table(['Device', 'Availability', 'Outages', 'MTBF', 'Mean recovery'], weak.map(d => [
    `${shape(d.availability < k.target ? 'down' : 'up')}<b>${esc(d.name)}</b>`, pct(d.availability), d.outages, dur(d.mtbf), dur(d.mttr)]), 'No data');
}

/* Rows: building and zone. Columns: 24 equal slices of the period. Darker means more device downtime. */
function heatMap(el, t) {
  if (!el.clientWidth || !t.kpi.heat.length) return;
  const w = el.clientWidth - 16, left = 150, rows = t.kpi.heat;
  const row = tv.on ? Math.max(16, Math.floor((el.clientHeight - 54) / rows.length)) : 24, h = rows.length * row + 22;
  const cw = (w - left) / 24, peak = Math.max(1, ...rows.flatMap(r => r.cells)), hours = (t.to - t.from) / 3600;
  let s = `<svg viewBox="0 0 ${w} ${h}" width="${w}">`;
  rows.forEach((r, i) => {
    s += `<text class="axis strong" x="4" y="${i * row + row / 2 + 3}">${esc(r.name)}</text>`;
    r.cells.forEach((v, c) => {
      const level = v === 0 ? 0 : Math.ceil(3 * v / peak);
      s += `<rect class="h${level}" x="${left + c * cw}" y="${i * row}" width="${cw - 2}" height="${row - 2}"><title>${esc(r.name)}: ${dur(v)} of device downtime</title></rect>`;
    });
  });
  for (let c = 0; c < 24; c += 4) s += `<text class="axis" x="${left + c * cw}" y="${h - 6}">${clock(t.from + c * (t.to - t.from) / 24, hours)}</text>`;
  el.innerHTML = s + '</svg><div class="keys"><span class="key h0">No downtime</span><span class="key h1">Low</span><span class="key h2">Medium</span><span class="key h3">High</span></div>';
}

function liveCharts(scope = tv.on ? tv.pages[tv.index]?.building ?? '' : '') {
  if (!data) return;
  const inScope = x => !scope || x.area.startsWith(scope + ' /');
  statusDonut($('c-status'), data.devices.filter(d => !scope || d.building === scope));
  openedChart($('c-opened'), data.incidents, data.now);
  const events = data.incidents.filter(inScope).flatMap(i => [[i.started, 'down', 'Went down', i], ...(i.resolved ? [[i.resolved, 'up', 'Recovered', i]] : [])])
    .filter(e => e[0] > data.now - 86400).sort((a, b) => b[0] - a[0]).slice(0, 30);
  $('feed').innerHTML = table(['Time', 'Event', 'Device', 'Location', 'Sev'], events.map(([at, kind, text, i]) =>
    [new Date(at * 1000).toLocaleTimeString('en-GB'), shape(kind) + text, `<b>${esc(i.name)}</b>`, esc(i.area), `<span class="tag ${esc(i.severity)}">${esc(i.severity)}</span>`]), 'No events');
}

function drawCharts(t) {
  rings($('c-rings'), t);
  typeBars($('c-bytype'), t);
  reliability(t);
  heatMap($('c-heat'), t);
  const total = new Map();
  for (const [at, , down] of t.series) total.set(at, (total.get(at) ?? 0) + down);
  stateTimeline($('c-state'), t);
  lineChart($('c-down'), t, [{name: 'Down', cls: 'zd', points: [...total]}], 0);
  const zones = [...new Set(t.series.map(r => r[1]))].sort();
  lineChart($('c-ping'), t, zones.map(z => ({name: z, cls: ZONE_CLASS[z] ?? 'z3',
    points: t.series.filter(r => r[1] === z && r[3] != null).map(r => [r[0], r[3]])})), 1);
}

async function loadTrends() {
  const hours = $('range').value;
  try {
    const t = await api('api/trends?hours=' + hours);
    document.querySelectorAll('.tf').forEach(e => e.textContent = $('range').selectedOptions[0].text);
    typeCards($('types'), t);
    offenders($('offenders'), t);
    drawCharts(t);
    tv.window = t;
    renderStrip();
    tv.update();
  } catch (e) { $('types').innerHTML = `<div class="empty">Trends unavailable: ${esc(e.message)}</div>`; }
}
