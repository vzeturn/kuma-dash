/* Devices & alerts: everything here is carried out in Uptime Kuma by the dashboard server. */
const manage = {
  data: null, draft: [],
  admin: () => data?.user.role === 'admin',

  async load() {
    try { this.data = await api('api/kuma', {signal: AbortSignal.timeout(40000)}); this.error(''); }
    catch (e) { this.data = null; this.error(e.message); }
    this.render();
  },
  error(text) { $('m-err').textContent = text; },

  async send(action, body) {
    return api('api/kuma', {method: 'POST', signal: AbortSignal.timeout(180000),
      headers: {'Content-Type': 'application/json', 'X-Requested-With': 'kuma-dash'}, body: JSON.stringify({action, ...body})});
  },

  render() {
    const d = this.data, admin = this.admin();
    document.querySelectorAll('#manage .admin').forEach(e => e.hidden = !admin);
    if (!d) { $('m-devices').innerHTML = $('m-maintenance').innerHTML = $('m-alerts').innerHTML = '<div class="empty">No data</div>'; return; }
    const live = new Map(data.devices.map(x => [x.id, x]));
    const q = $('m-text').value.trim().toLowerCase();
    const list = d.devices.filter(x => x.kind !== 'group' && (!q || `${x.name} ${x.target}`.toLowerCase().includes(q)))
      .sort((a, b) => a.name.localeCompare(b.name));
    const button = (act, id, text) => `<button class="btn ghost" data-m="${act}" data-id="${id}">${text}</button>`;
    $('m-devices').innerHTML = table(['Device', 'Check', 'Address', 'Every', 'Retries', 'State', ''], list.map(x => {
      const s = live.get(String(x.id));
      return [`<b>${esc(x.name)}</b>${s && !s.conforming ? '<br><small>Name does not follow the standard</small>' : ''}`,
        esc(x.kind === 'port' ? 'TCP port' : x.kind), esc(x.target ?? '') + (x.kind === 'port' ? ':' + esc(x.port) : ''), x.interval + ' s', x.retries,
        !x.active ? 'Paused' : s ? shape(['down', 'up', 'warn', 'mnt'][s.status]) + label[s.status] : 'Waiting for the first check',
        `<div class="row">${admin ? button('edit', x.id, 'Edit') : ''}${x.active ? button('pause', x.id, 'Pause') : button('resume', x.id, 'Resume')}${admin ? button('delete', x.id, 'Delete') : ''}</div>`];
    }), 'No devices yet. Add one, or import your inventory as CSV.');
    const utc = s => new Date(s.replace(' ', 'T') + 'Z').toLocaleString('en-GB');
    const when = r => r ? `${utc(r.startDate)} → ${utc(r.endDate)}` : '—';
    $('m-maintenance').innerHTML = table(['Title', 'Period', 'Status', ''], d.maintenance.map(x =>
      [`<b>${esc(x.title)}</b>`, when(x.range), esc((x.status ?? '').replace('-', ' ')), button('end', x.id, 'Remove')]), 'No maintenance planned');
    const kinds = {smtp: 'E-mail', teams: 'Microsoft Teams', telegram: 'Telegram', webhook: 'Webhook'};
    $('m-alerts').innerHTML = table(['Channel', 'Type', 'New devices', ''], d.alerts.map(x =>
      [`<b>${esc(x.name)}</b>`, esc(kinds[x.kind] ?? x.kind), x.default ? 'Added automatically' : 'Not added',
        admin ? `<div class="row">${button('test', x.id, 'Send test')}${button('unalert', x.id, 'Delete')}</div>` : '']), 'No alert channel: nobody is notified when a device goes down');
  },

  /* Run a change, keep the dialog open on error, then show the new state. */
  async change(dialog, action, body) {
    const err = dialog ? dialog.querySelector('.err') : $('m-err');
    const buttons = document.querySelectorAll('#manage button, .m-dlg button');
    err.textContent = 'Working…';
    buttons.forEach(b => b.disabled = true);
    try {
      const r = await this.send(action, body);
      err.textContent = '';
      dialog?.close();
      await this.load();
      if (r.failed.length) this.error(`${r.failed.length} not saved: ${r.failed.slice(0, 5).join('; ')}`);
      return true;
    } catch (e) { err.textContent = e.message; return false; }
    finally { document.querySelectorAll('#manage button, .m-dlg button').forEach(b => b.disabled = false); }
  },

  device(x) {
    const f = $('dev-form');
    f.reset();
    f.dataset.id = x?.id ?? '';
    const own = x && !['ping', 'port', 'http'].includes(x.kind);
    f.kind.innerHTML = own ? `<option value="${esc(x.kind)}">${esc(x.kind)}</option>`
      : '<option value="ping">Ping (ICMP)</option><option value="port">TCP port</option><option value="http">Web page (HTTP)</option>';
    $('dev-title').textContent = x ? 'Edit device' : 'Add device';
    if (x) { f.elements.name.value = x.name; f.kind.value = x.kind; f.address.value = x.target ?? ''; f.port.value = x.port ?? ''; f.interval.value = x.interval; f.retries.value = x.retries; }
    this.shape();
    $('dev-dlg').showModal();
  },
  shape() {
    const f = $('dev-form'), k = f.kind.value;
    $('dev-port').hidden = k !== 'port';
    $('dev-address').hidden = !['ping', 'port', 'http'].includes(k);
    f.address.placeholder = k === 'http' ? 'https://server.local/' : '10.10.3.21';
    const n = f.elements.name.value.trim();
    $('dev-hint').textContent = !n || /^[^-]+-(OF|SF|SR)-[^-]+-(FW|RTR|CORE|SW|AP|SRV|UPS|PRN|CAM|PC)-\d{2,}$/.test(n)
      ? 'BUILDING-ZONE-LOCATION-TYPE-NN. Zone: OF, SF, SR. Type: FW, RTR, CORE, SW, AP, SRV, UPS, PRN, CAM, PC.'
      : 'This name does not follow the standard: building, zone and severity will not be recognised.';
  },

  /* CSV with a header row: device_name and ip are used; check, port, interval and retries are optional. */
  csv(text) {
    const first = text.replace(/^\uFEFF/, '');
    const head = first.slice(0, first.search(/\r?\n|$/));
    const sep = (head.match(/;/g) ?? []).length > (head.match(/,/g) ?? []).length ? ';' : ',';
    const rows = [[]];
    let cell = '', quoted = false;
    for (let i = 0; i < first.length; i++) {
      const c = first[i];
      if (quoted) { if (c === '"' && first[i + 1] === '"') { cell += '"'; i++; } else if (c === '"') quoted = false; else cell += c; }
      else if (c === '"') quoted = true;
      else if (c === sep) { rows.at(-1).push(cell); cell = ''; }
      else if (c === '\n') { rows.at(-1).push(cell); cell = ''; rows.push([]); }
      else if (c !== '\r') cell += c;
    }
    rows.at(-1).push(cell);
    const names = rows.shift().map(h => h.trim().toLowerCase());
    const col = (...keys) => names.findIndex(n => keys.includes(n));
    const at = {name: col('device_name', 'name'), ip: col('ip', 'address', 'hostname'), kind: col('check'), port: col('port'), interval: col('interval'), retries: col('retries')};
    if (at.name < 0 || at.ip < 0) throw new Error('The first row must contain the columns device_name and ip');
    const get = (r, k) => (r[at[k]] ?? '').trim();
    const exists = new Set(this.data?.devices.map(d => d.name.toLowerCase()));
    return rows.filter(r => r.some(c => c.trim())).map(r => {
      const name = get(r, 'name'), port = Number(get(r, 'port')) || null;
      const d = {name, target: get(r, 'ip'), kind: get(r, 'kind').toLowerCase() || (port ? 'port' : 'ping'), port,
        interval: Number(get(r, 'interval')) || 60, retries: get(r, 'retries') === '' ? 2 : Number(get(r, 'retries'))};
      const skip = !name ? 'No name' : !d.target ? 'No address' : exists.has(name.toLowerCase()) ? 'Already exists' : '';
      exists.add(name.toLowerCase());
      return {d, skip};
    });
  },

  alertFields() {
    const k = $('alert-form').type.value;
    document.querySelectorAll('#alert-form [data-kind]').forEach(e => {
      e.hidden = e.dataset.kind !== k;
      e.querySelectorAll('input,select').forEach(i => i.disabled = e.hidden);
    });
  }
};

document.querySelector('[data-tab=manage]').addEventListener('click', () => manage.load());
$('m-text').oninput = () => manage.render();
$('m-add').onclick = () => manage.device(null);
$('dev-form').oninput = () => manage.shape();
$('dev-form').onsubmit = e => {
  e.preventDefault();
  const f = e.target;
  manage.change($('dev-dlg'), 'save_devices', {devices: [{id: f.dataset.id ? +f.dataset.id : null, name: f.elements.name.value,
    kind: f.kind.value, target: f.address.value, port: +f.port.value || null, interval: +f.interval.value, retries: +f.retries.value}]});
};
$('m-import').onclick = () => { $('csv-file').value = ''; $('csv-file').click(); };
$('csv-file').onchange = async e => {
  const file = e.target.files[0];
  if (!file) return;
  try {
    const rows = manage.csv(await file.text());
    manage.draft = rows.filter(r => !r.skip).map(r => r.d);
    $('csv-preview').innerHTML = table(['Device', 'Check', 'Address', 'Result'], rows.map(({d, skip}) =>
      [esc(d.name), esc(d.kind), esc(d.target) + (d.port ? ':' + d.port : ''), skip ? `Skipped: ${skip}` : '<b>Will be added</b>']), 'The file has no devices');
    $('csv-go').textContent = `Add ${manage.draft.length} devices`;
    $('csv-go').hidden = !manage.draft.length;
    $('csv-dlg').querySelector('.err').textContent = '';
    $('csv-dlg').showModal();
  } catch (x) { manage.error(x.message); }
};
$('csv-go').onclick = () => manage.change($('csv-dlg'), 'save_devices', {devices: manage.draft});

$('m-plan').onclick = () => {
  const f = $('mnt-form');
  f.reset();
  const local = t => new Date(t - new Date(t).getTimezoneOffset() * 60000).toISOString().slice(0, 16);
  f.from.value = local(Date.now());
  f.to.value = local(Date.now() + 2 * 3600e3);
  f.devices.innerHTML = [...(manage.data?.devices ?? [])].filter(d => d.kind !== 'group').sort((a, b) => a.name.localeCompare(b.name))
    .map(d => `<option value="${d.id}">${esc(d.name)}</option>`).join('');
  $('mnt-dlg').showModal();
};
$('mnt-form').onsubmit = e => {
  e.preventDefault();
  const f = e.target, utc = v => new Date(v).toISOString().slice(0, 19).replace('T', ' ');
  manage.change($('mnt-dlg'), 'add_maintenance', {title: f.elements.title.value, from: utc(f.from.value), to: utc(f.to.value),
    devices: [...f.devices.selectedOptions].map(o => +o.value)});
};

$('m-alert').onclick = () => { $('alert-form').reset(); manage.alertFields(); $('alert-dlg').showModal(); };
$('alert-form').onchange = () => manage.alertFields();
$('alert-form').onsubmit = e => {
  e.preventDefault();
  const f = e.target, config = Object.fromEntries(new FormData(f));
  config.isDefault = f.isDefault.checked;
  config.applyExisting = f.applyExisting.checked;
  if (config.type === 'smtp') { config.smtpPort = +config.smtpPort; config.smtpSecure = config.smtpSecure === 'true'; }
  if (config.type === 'webhook') { config.httpMethod = 'post'; config.webhookContentType = 'json'; }
  if (config.type === 'telegram') config.telegramServerUrl = 'https://api.telegram.org';
  manage.change($('alert-dlg'), 'add_alert', {config});
};
document.querySelectorAll('.m-dlg [data-close]').forEach(b => b.onclick = () => b.closest('dialog').close());

/* Deleting asks for a second click on the same button instead of a browser pop-up. */
$('manage').addEventListener('click', async e => {
  const b = e.target.closest('[data-m]');
  if (!b) return;
  const id = +b.dataset.id, act = b.dataset.m;
  if (act === 'edit') return manage.device(manage.data.devices.find(d => d.id === id));
  if (['delete', 'end', 'unalert'].includes(act) && !b.dataset.sure) {
    b.dataset.sure = 1;
    b.textContent = act === 'delete' ? 'Delete with history?' : 'Confirm?';
    setTimeout(() => { if (b.isConnected) { delete b.dataset.sure; b.textContent = act === 'end' ? 'Remove' : 'Delete'; } }, 4000);
    return;
  }
  const ok = await manage.change(null, {delete: 'delete_device', pause: 'pause', resume: 'resume', end: 'delete_maintenance', test: 'test_alert', unalert: 'delete_alert'}[act], {id});
  if (ok && act === 'test') manage.error('Test message sent');
});
