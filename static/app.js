const $ = id => document.getElementById(id);
const esc = s => String(s ?? '').replace(/[&<>"']/g, c => `&#${c.charCodeAt(0)};`);
const label = ['Down', 'Up', 'Pending', 'Maintenance'];
const time = t => t ? new Date(t * 1000).toLocaleString('en-GB') : '—';
const dur = s => s == null ? '—' : s < 60 ? s + ' s' : s < 3600 ? (s/60|0) + ' min'
  : s < 86400 ? `${s/3600|0} h ${(s%3600)/60|0} min` : `${s/86400|0} d ${(s%86400)/3600|0} h`;
const pct = v => v == null ? '—' : (Math.floor(v * 100000) / 1000).toFixed(3) + '%';
const kpi = (t, v, c) => `<div class="kpi k-${c}">${t}<b>${v}</b></div>`;
const table = (head, rows, none) => rows.length
  ? `<table><tr>${head.map(h => `<th>${h}</th>`).join('')}</tr>${rows.map(r => `<tr>${r.map(c => `<td>${c}</td>`).join('')}</tr>`).join('')}</table>`
  : `<div class="empty">${none}</div>`;
let data, building = '', zone = '', editing = null;
const uniq = a => [...new Set(a)].sort();
const options = (el, all, list) => {
  const v = el.value;
  const html = `<option value="">${all}</option>` + list.map(x => `<option>${esc(x)}</option>`).join('');
  if (el.dataset.html !== html) { el.innerHTML = html; el.dataset.html = html; el.value = list.includes(v) ? v : ''; }
};

function incidentTable(list) {
  const canEdit = data.user.role !== 'viewer';
  const causes = analyse(data.devices).byId;
  const behind = i => { const d = causes.get(i.monitor_id); return !i.resolved && d?.cause && d.cause !== d ? `<br><small>Behind ${esc(d.cause.name)}</small>` : ''; };
  return table(['Sev', 'Device', 'Started', 'Duration', 'Acknowledged', 'Owner / Ticket', 'ServiceNow', 'Status', ''], list.map(i => [
    `<span class="tag ${esc(i.severity)}">${esc(i.severity)}</span>`,
    `<b>${esc(i.name)}</b><br>${esc(i.area)}`,
    time(i.started),
    `<span class="${i.resolve_breached ? 'late' : ''}">${dur((i.resolved ?? data.now) - i.started)}${i.resolve_breached ? ' · SLA breached' : ''}</span>`,
    i.acked ? `${esc(i.acked_by)}<br>${time(i.acked)}` : `<span class="${i.ack_breached ? 'late' : ''}">Not yet${i.ack_breached ? ' · SLA breached' : ''}</span>`,
    `${esc(i.owner) || '—'}<br>${esc(i.ticket)}`,
    ticketCell(i),
    i.resolved ? 'Resolved' : '<b>Open</b>' + behind(i),
    canEdit ? `<button class="btn" data-inc="${i.id}">Handle</button>` : ''
  ]), 'No incidents');
}

function render() {
  const dev = data.devices, open = data.incidents.filter(i => !i.resolved);
  const n = s => dev.filter(d => d.status === s).length;
  $('clock').textContent = data.updated ? 'Updated ' + time(data.updated) : 'No data yet';
  $('who').textContent = `${data.user.name} (${data.user.role})`;
  $('audit-tab').hidden = data.user.role !== 'admin';
  $('settings-tab').hidden = data.user.role !== 'admin';
  $('manage-tab').hidden = !data.managed || data.user.role === 'viewer';
  $('count').textContent = open.length ? `(${open.length})` : '';
  const empty = !dev.length && data.error === 'No devices yet';
  warn(empty ? (data.managed && data.user.role === 'admin' ? 'No devices yet. Open "Devices & alerts" to add or import them.' : 'No devices yet.')
    : data.stale || data.error ? 'STALE DATA: cannot read Uptime Kuma. ' + (data.error || '') : '');
  if (empty) document.querySelector('main').classList.remove('stale');
  renderStrip();
  const zones = uniq(dev.map(d => d.zone));
  const cell = (b, z) => {
    const l = dev.filter(d => d.building === b && d.zone === z);
    if (!l.length) return '<span class="mute">—</span>';
    const bad = l.filter(d => d.status === 0).length;
    const kind = bad ? 'down' : l.some(d => d.status === 2) ? 'warn' : l.some(d => d.status === 3) ? 'mnt' : 'up';
    return `<button class="cell ${b === building && z === zone ? 'on' : ''}" data-b="${esc(b)}" data-z="${esc(z)}">${shape(kind)}${bad ? `<b>${bad} down</b> / ${l.length}` : `${l.filter(d => d.status === 1).length}/${l.length} up`}</button>`;
  };
  $('matrix').innerHTML = table(['Building', ...zones.map(esc)],
    uniq(dev.map(d => d.building)).map(b => [`<b>${esc(b)}</b>`, ...zones.map(z => cell(b, z))]), 'No devices');
  $('top').innerHTML = incidentTable(open);
  $('done').innerHTML = incidentTable(data.incidents.filter(i => i.resolved && i.resolved > data.now - 86400));
  renderSla();
  liveCharts();
  const wrong = dev.filter(d => !d.conforming);
  $('naming').textContent = wrong.length
    ? `${wrong.length}/${dev.length} devices do not follow the naming standard: ${wrong.slice(0, 5).map(d => d.name).join(', ')}${wrong.length > 5 ? '…' : ''}` : '';
  options($('f-building'), 'All buildings', uniq(dev.map(d => d.building)));
  options($('f-zone'), 'All zones', zones);
  options($('f-type'), 'All types', uniq(dev.map(d => d.device_type)));
  $('f-building').value = building;
  $('f-zone').value = zone;
  renderDevices();
  if (manage.data && !document.querySelector('#manage [data-sure]')) manage.render();
  renderMap(data);
  if (!tv.on) renderSite('');
  $('snow-error').textContent = data.snow?.error ? 'ServiceNow sync failing: ' + data.snow.error : '';
  if ($('dlg').open) showTicket();
  tv.update();
  $('list').innerHTML = incidentTable(data.incidents);
}

const shape = kind => `<i class="shape sh-${kind}" aria-hidden="true"></i>`;

/* Single strip of headline figures; availability comes from the selected time range. */
function renderStrip() {
  if (!data) return;
  const dev = data.devices, open = data.incidents.filter(i => !i.resolved);
  const down = dev.filter(d => d.status === 0).length;
  const causes = [...analyse(dev).byId.values()].filter(d => d.cause === d).length;
  const types = tv.window?.types ?? [];
  const up = types.reduce((s, t) => s + t.uptime, 0), lost = types.reduce((s, t) => s + t.downtime, 0);
  const acked = data.incidents.filter(i => i.acked).map(i => i.acked - i.started);
  const item = (title, value, note, alert) => `<div class="stat ${alert ? 'alert' : ''}"><span>${title}</span><b>${value}</b><small>${note}</small></div>`;
  $('kpis').innerHTML = item('Active problems', causes, 'root causes', causes)
    + item('Devices down', down, `of ${dev.length} monitored`, down)
    + item('Availability', up + lost ? pct(up / (up + lost)) : '—', $('range').selectedOptions[0].text.toLowerCase())
    + item('Unacknowledged', open.filter(i => !i.acked).length, `${open.length} open incidents`, open.some(i => !i.acked))
    + item('Mean time to acknowledge', dur(acked.length ? Math.round(acked.reduce((a, b) => a + b, 0) / acked.length) : null), 'open and last 24 h')
    + item('Maintenance / pending', `${dev.filter(d => d.status === 3).length} / ${dev.filter(d => d.status === 2).length}`, 'devices');
}

function renderSla() {
  const mean = a => a.length ? dur(Math.round(a.reduce((x, y) => x + y, 0) / a.length)) : '—';
  const rows = ['P1', 'P2', 'P3', 'P4'].map(sev => {
    const l = data.incidents.filter(i => i.severity === sev);
    const breach = k => { const n = l.filter(i => i[k]).length; return n ? `<span class="late">${n}</span>` : '0'; };
    return [`<span class="tag ${sev}">${sev}</span>`, l.length, l.filter(i => !i.resolved).length,
      mean(l.filter(i => i.acked).map(i => i.acked - i.started)),
      mean(l.filter(i => i.resolved).map(i => i.resolved - i.started)),
      breach('ack_breached'), breach('resolve_breached')];
  });
  $('sla').innerHTML = table(['Sev', 'Incidents', 'Open', 'Mean to acknowledge', 'Mean to resolve', 'Response breaches', 'Resolution breaches'], rows, '');
}

/* Depth behind the topology: the selected building (or the whole site) by device type and by location. */
function renderSite(scope) {
  const dev = data.devices.filter(d => !scope || d.building === scope);
  const causes = analyse(data.devices).byId;
  const down = dev.filter(d => d.status === 0);
  const roots = down.filter(d => causes.get(d.id)?.cause?.id === d.id);
  const ms = l => { const p = l.filter(d => d.status === 1 && d.ping_ms != null); return p.length ? Math.round(p.reduce((a, d) => a + d.ping_ms, 0) / p.length) + ' ms' : '—'; };
  const num = n => n ? `<span class="late">${n}</span>` : '0';
  const group = key => uniq(dev.map(d => d[key])).map(k => [k, dev.filter(d => d[key] === k)])
    .sort((a, b) => b[1].filter(d => d.status === 0).length - a[1].filter(d => d.status === 0).length || a[0].localeCompare(b[0]));
  const rows = key => group(key).map(([k, l]) => {
    const bad = l.filter(d => d.status === 0).length;
    return [`${shape(bad ? 'down' : 'up')}${esc(k)}`, l.length, num(bad), ms(l)];
  });
  $('map-scope').textContent = scope ? 'Building ' + scope : 'Whole site';
  const item = (t, v, alert) => `<div class="stat ${alert ? 'alert' : ''}"><span>${t}</span><b>${v}</b></div>`;
  $('site').innerHTML = `<div class="mini">${item('Devices', dev.length)}${item('Down', down.length, down.length)}${item('Root causes', roots.length, roots.length)}${item('Mean latency', ms(dev))}</div>`
    + (roots.length ? table(['Root cause', 'Down for', 'Behind it'], roots.map(d => [`${shape('down')}<b>${esc(d.name)}</b>`,
      dur(Math.max(0, data.now - d.since)), [...causes.values()].filter(x => x.cause?.id === d.id && x.id !== d.id).length + ' devices']), '') : '')
    + table(['Device type', 'Total', 'Down', 'Latency'], rows('device_type'), '')
    + table(['Location', 'Total', 'Down', 'Latency'], rows('area'), '');
}

function renderDevices() {
  const q = $('f-text').value.trim().toLowerCase(), type = $('f-type').value;
  const list = data.devices.filter(d => (!building || d.building === building) && (!zone || d.zone === zone)
    && (!type || d.device_type === type) && (!q || d.name.toLowerCase().includes(q)));
  $('devices').innerHTML = uniq(list.map(d => d.area)).map(a => `<div class="loc"><h3>${esc(a)}</h3><div class="tiles">`
    + list.filter(d => d.area === a).sort((x, y) => (x.status === 1) - (y.status === 1) || x.name.localeCompare(y.name))
      .map(d => `<div class="tile s${d.status}">${shape(['down', 'up', 'warn', 'mnt'][d.status])}<b>${esc(d.name)}</b><small>${esc(d.device_type)} · ${esc(d.severity)} · ${label[d.status]}${d.status === 1 && d.ping_ms != null ? ` · ${Math.round(d.ping_ms)} ms` : ''}</small></div>`).join('')
    + '</div></div>').join('') || '<div class="empty">No devices match the filters</div>';
}

function warn(msg) {
  $('banner').hidden = !msg;
  $('banner').textContent = msg;
  document.querySelector('main').classList.toggle('stale', !!msg);
}

async function api(url, opt) {
  const r = await fetch(url, {signal: AbortSignal.timeout(8000), ...opt});
  if (!r.ok) throw new Error(await r.text() || 'HTTP ' + r.status);
  return r.status === 204 ? null : r.json();
}

async function load() {
  try { data = await api('api/snapshot'); render(); }
  catch (e) { warn('CONNECTION LOST to dashboard server: ' + e.message); }
}

async function loadReport() {
  const m = $('month').value;
  $('csv-dev').href = `api/report.csv?month=${m}&kind=devices`;
  $('csv-inc').href = `api/report.csv?month=${m}&kind=incidents`;
  try {
    const r = await api('api/report?month=' + m);
    const known = r.devices.filter(d => d.availability != null);
    $('rkpis').innerHTML = kpi('Average availability', pct(known.length ? known.reduce((s, d) => s + d.availability, 0) / known.length : null), 'green')
      + kpi('Incidents', r.incidents, 'down') + kpi('MTTA', dur(r.mtta), 'orange') + kpi('MTTR', dur(r.mttr), 'blue')
      + kpi('SLA met', r.sla_met == null ? '—' : (r.sla_met * 100).toFixed(1) + '%', 'gold');
    $('rtable').innerHTML = table(['Location', 'Device', 'Availability', 'Downtime', 'Coverage'],
      r.devices.map(d => [esc(d.area), esc(d.name), pct(d.availability), dur(d.down_seconds), (d.coverage * 100).toFixed(1) + '%']),
      'No data for this month');
    $('rnote').textContent = 'Targets (response / resolution): ' + Object.entries(r.sla).map(([k, v]) => `${k} ${dur(v[0]*60)} / ${dur(v[1]*60)}`).join('; ')
      + '. Low coverage means the figures are not yet conclusive.';
  } catch (e) { $('rtable').innerHTML = `<div class="empty">${esc(e.message)}</div>`; $('rkpis').innerHTML = ''; }
}

async function loadAudit() {
  try {
    const rows = await api('api/audit');
    $('alog').innerHTML = table(['Time', 'User', 'Action', 'Detail'],
      rows.map(a => [time(a.ts), esc(a.user), esc(a.action), esc(a.detail)]), 'No records');
  } catch (e) { $('alog').innerHTML = `<div class="empty">${esc(e.message)}</div>`; }
}

document.addEventListener('click', e => {
  const b = e.target.closest('button');
  if (!b) return;
  if (b.dataset.tab) {
    document.querySelectorAll('nav button').forEach(x => x.classList.toggle('on', x === b));
    document.querySelectorAll('main section').forEach(s => s.hidden = s.id !== b.dataset.tab);
    if (b.dataset.tab === 'report') loadReport();
    if (b.dataset.tab === 'audit') loadAudit();
  } else if (b.dataset.b) {
    const same = building === b.dataset.b && zone === b.dataset.z;
    building = same ? '' : b.dataset.b;
    zone = same ? '' : b.dataset.z;
    render();
  } else if (b.dataset.inc) {
    editing = data.incidents.find(i => i.id === +b.dataset.inc);
    $('dlg-title').textContent = `#${editing.id} · ${editing.name}`;
    $('owner').value = editing.owner || data.user.name;
    $('ticket').value = editing.ticket;
    $('note').value = editing.note;
    $('dlg-err').textContent = '';
    $('snow-text').value = '';
    showTicket();
    $('dlg').showModal();
  }
});

$('save').onclick = async () => {
  try {
    await api('api/incidents/' + editing.id, {method: 'POST',
      headers: {'Content-Type': 'application/json', 'X-Requested-With': 'kuma-dash'},
      body: JSON.stringify({owner: $('owner').value, ticket: $('ticket').value, note: $('note').value})});
    $('dlg').close();
    load();
  } catch (e) { $('dlg-err').textContent = e.message; }
};

$('f-building').onchange = e => { building = e.target.value; render(); };
$('f-zone').onchange = e => { zone = e.target.value; render(); };
$('f-type').onchange = renderDevices;
$('f-text').oninput = renderDevices;
const brand = () => fetch('api/brand').then(r => r.json()).then(b => {
  $('org').textContent = b.org;
  document.title = `${b.org} · IT Infrastructure Monitoring`;
  if (b.logo) $('logo').src = 'logo?' + Date.now();
  $('logo').hidden = !b.logo;
});
brand();
$('expand').onclick = () => { expandAll = !expandAll; $('expand').textContent = expandAll ? 'Collapse healthy groups' : 'Show all devices'; renderMap(data); };
$('full').onclick = () => document.fullscreenElement ? document.exitFullscreen() : document.documentElement.requestFullscreen();
$('range').onchange = loadTrends;
const theme = dark => { document.body.classList.toggle('dark', dark); try { localStorage.setItem('ui-theme', dark ? 'dark' : 'light'); } catch {} };
let saved = 'light';
try { saved = localStorage.getItem('ui-theme') || 'light'; } catch {}
theme(saved === 'dark');
$('theme').onclick = () => theme(!document.body.classList.contains('dark'));
loadTrends();
setInterval(loadTrends, 30000);
tv.init();
function showTicket() {
  const i = data.incidents.find(x => x.id === editing?.id);
  $('snow-box').hidden = !data.snow;
  if (!i || !data.snow) return;
  $('ticket').readOnly = !!i.snow;
  if (i.snow) $('ticket').value = i.snow.number;
  $('snow-info').innerHTML = i.snow ? `${ticketCell(i)}` : 'No ticket yet';
  $('snow-text-label').hidden = !i.snow;
  document.querySelector('[data-snow=create]').hidden = !!i.snow;
  document.querySelector('[data-snow=note]').hidden = !i.snow;
  document.querySelector('[data-snow=resolve]').hidden = !i.snow || !i.resolved;
}

function ticketCell(i) {
  if (!i.snow) return '—';
  const url = `${data.snow?.url}/nav_to.do?uri=${encodeURIComponent('incident.do?sys_id=' + i.snow.sys_id)}`;
  return `<a href="${esc(url)}" target="_blank" rel="noopener">${esc(i.snow.number)}</a><br>${esc(i.snow.state)}${i.snow.assignee ? ' · ' + esc(i.snow.assignee) : ''}`;
}

document.querySelectorAll('[data-snow]').forEach(b => b.addEventListener('click', async () => {
  b.disabled = true;
  $('dlg-err').textContent = '';
  try {
    await api(`api/incidents/${editing.id}/snow`, {method: 'POST', signal: AbortSignal.timeout(90000),
      headers: {'Content-Type': 'application/json', 'X-Requested-With': 'kuma-dash'},
      body: JSON.stringify({action: b.dataset.snow, text: $('snow-text').value})});
    $('snow-text').value = '';
    await load();
  } catch (e) { $('dlg-err').textContent = e.message; }
  b.disabled = false;
}));

const d = new Date();
$('month').value = `${d.getFullYear()}-${String(d.getMonth() + 1).padStart(2, '0')}`;
$('month').onchange = loadReport;
(async function tick() { await load(); setTimeout(tick, 5000); })();
