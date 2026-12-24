/* Settings page (administrators). Changes take effect at once, without a restart. */
const settings = {
  s: null,

  async load() {
    try { this.s = await api('api/settings'); this.render(); }
    catch (e) { $('set-general').querySelector('.err').textContent = e.message; }
  },

  /* `box` is the form or panel whose message line shows the outcome. */
  async save(box, section, body, done = 'Saved') {
    const msg = box.querySelector('.err');
    msg.textContent = 'Saving…';
    try {
      this.s = await api('api/settings', {method: 'POST', signal: AbortSignal.timeout(30000),
        headers: {'Content-Type': 'application/json', 'X-Requested-With': 'kuma-dash'}, body: JSON.stringify({section, ...body})});
      this.render(section); // other forms may hold unsaved input
      msg.textContent = done;
      setTimeout(() => { if (msg.textContent === done) msg.textContent = ''; }, 4000);
      load();
      return true;
    } catch (e) { msg.textContent = e.message; return false; }
  },

  render(only) {
    const s = this.s, g = $('set-general'), n = $('set-snow'), is = (...x) => !only || x.includes(only);
    $('logo-clear').hidden = !s.logo;
    if (is('general')) this.general(s, g);
    if (is('sla')) this.sla(s);
    if (is('save_user', 'delete_user')) this.users(s);
    if (is('snow')) this.snow(s.snow, n);
    if (is('cabling')) this.cabling();
  },
  general(s, g) {
    g.org.value = s.org;
    g.tz.value = s.tz_hours;
    g.target.value = +s.target.toFixed(3);
  },
  sla(s) {
    $('sla-rows').innerHTML = table(['Severity', 'Response (minutes)', 'Resolution (minutes)'], ['P1', 'P2', 'P3', 'P4'].map(p => [
      `<span class="tag ${p}">${p}</span>`, ...[0, 1].map(i => `<input type="number" min="1" max="525600" required name="${p}${i}" value="${s.sla[p]?.[i] ?? ''}" aria-label="${p} ${i ? 'resolution' : 'response'}">`)]), '');
  },
  users(s) {
    $('user-add').hidden = !s.users;
    $('user-list').innerHTML = s.users ? table(['User', 'Role', ''], s.users.map(u => [`<b>${esc(u.name)}</b>`, u.role,
      `<div class="row"><button type="button" class="btn ghost" data-user="${esc(u.name)}">Edit</button><button type="button" class="btn ghost" data-deluser="${esc(u.name)}">Delete</button></div>`]), 'No users')
      : '<div class="empty">Users sign in through single sign-on. Roles are set by OPERATORS and ADMINS in the settings file.</div>';
  },
  snow(w, n) {
    n.url.value = w.url; n.method.value = w.client_id ? 'oauth' : 'basic';
    n.account.value = w.client_id || w.user; n.secret.value = '';
    n.secret.placeholder = w.has_secret || w.has_password ? 'Unchanged' : '';
    n.group.value = w.group; n.caller.value = w.caller; n.after.value = w.after; n.resolve.checked = w.auto_resolve; n.close.value = w.close_code;
    const auto = w.auto.split(',').map(x => x.trim());
    n.querySelectorAll('[name=auto]').forEach(c => c.checked = auto.includes(c.value));
  },

  /* One row per device: automatic, top of the tree, or a chosen uplink. */
  cabling(from = this.s.topology) {
    const names = data.devices.map(d => d.name).sort(), byId = new Map(data.devices.map(d => [d.id, d.name]));
    $('cable-rows').innerHTML = table(['Device', 'Uplink', 'In use'], [...data.devices].sort((a, b) => a.name.localeCompare(b.name)).map(d => {
      const v = from[d.name];
      const opt = (value, text, on) => `<option value="${esc(value)}" ${on ? 'selected' : ''}>${esc(text)}</option>`;
      const missing = v && !names.includes(v) ? opt('=' + v, v + ' (not monitored)', true) : '';
      return [`<b>${esc(d.name)}</b>`,
        `<select data-cable="${esc(d.name)}" aria-label="Uplink of ${esc(d.name)}">${opt('auto', 'Automatic (from the name)', v === undefined)}${opt('=', 'None: top of the network', v === '')}${missing}${names.filter(x => x !== d.name).map(x => opt('=' + x, x, v === x)).join('')}</select>`,
        esc(byId.get(d.uplink) ?? 'None')];
    }), 'No devices yet');
  },
  uplinks() {
    // Entries of devices that are paused or not monitored right now are kept.
    const shown = new Set(data.devices.map(d => d.name));
    const out = Object.fromEntries(Object.entries(this.s.topology).filter(([k]) => !shown.has(k)));
    document.querySelectorAll('[data-cable]').forEach(e => { if (e.value !== 'auto') out[e.dataset.cable] = e.value.slice(1); });
    return out;
  },

  user(u) {
    const f = $('user-form');
    f.reset();
    f.elements.name.value = u?.name ?? '';
    f.elements.name.readOnly = !!u;
    f.role.value = u?.role ?? 'operator';
    f.password.required = !u;
    $('user-title').textContent = u ? 'Edit user' : 'Add user';
    $('user-hint').textContent = (u ? 'Leave empty to keep the current password. ' : '') + 'At least 12 characters.';
    f.querySelector('.err').textContent = '';
    $('user-dlg').showModal();
  }
};

document.querySelector('[data-tab=settings]').addEventListener('click', () => settings.load());
$('set-general').onsubmit = e => {
  e.preventDefault();
  const f = e.target;
  settings.save(f, 'general', {org: f.org.value, tz_hours: +f.tz.value, target: +f.target.value})
    .then(ok => ok && brand());
};
$('logo-file').onchange = async e => {
  const file = e.target.files[0];
  if (!file) return;
  const bytes = new Uint8Array(await file.arrayBuffer());
  const box = $('set-general');
  if (bytes.length > 300000) { box.querySelector('.err').textContent = 'The logo must be smaller than 300 KB'; return; }
  let text = '';
  bytes.forEach(b => text += String.fromCharCode(b));
  if (await settings.save(box, 'logo', {data: btoa(text)}, 'Logo saved')) brand();
  e.target.value = '';
};
$('logo-clear').onclick = async () => { if (await settings.save($('set-general'), 'logo', {data: ''}, 'Logo removed')) brand(); };
$('set-sla').onsubmit = e => {
  e.preventDefault();
  const f = e.target.elements;
  settings.save(e.target, 'sla', {targets: Object.fromEntries(['P1', 'P2', 'P3', 'P4'].map(p => [p, [+f[p + 0].value, +f[p + 1].value]]))});
};
$('user-add').onclick = () => settings.user(null);
$('user-form').onsubmit = async e => {
  e.preventDefault();
  const f = e.target;
  if (await settings.save(f, 'save_user', {name: f.elements.name.value.trim(), role: f.role.value, password: f.password.value})) $('user-dlg').close();
};
$('user-list').onclick = e => {
  const b = e.target.closest('button');
  if (!b) return;
  if (b.dataset.user) return settings.user(settings.s.users.find(u => u.name === b.dataset.user));
  if (!b.dataset.sure) {
    b.dataset.sure = 1; b.textContent = 'Confirm?';
    setTimeout(() => { if (b.isConnected) { delete b.dataset.sure; b.textContent = 'Delete'; } }, 4000);
    return;
  }
  settings.save($('set-users'), 'delete_user', {name: b.dataset.deluser}, 'User deleted');
};
$('set-snow').onsubmit = e => {
  e.preventDefault();
  const f = e.target, oauth = f.method.value === 'oauth', v = x => x ? f.account.value.trim() : '', p = x => x ? f.secret.value : '';
  settings.save(f, 'snow', {url: f.url.value.trim(), client_id: v(oauth), client_secret: p(oauth), user: v(!oauth), password: p(!oauth),
    group: f.group.value, caller: f.caller.value, auto: [...f.querySelectorAll('[name=auto]:checked')].map(c => c.value),
    after: +f.after.value, auto_resolve: f.resolve.checked, close_code: f.close.value});
};
$('snow-test').onclick = async () => {
  const msg = $('set-snow').querySelector('.err');
  msg.textContent = 'Testing the saved settings…';
  try {
    const r = await fetch('api/settings/snow-test', {method: 'POST', headers: {'X-Requested-With': 'kuma-dash'}, signal: AbortSignal.timeout(45000)});
    msg.textContent = r.ok ? 'Connection works' : await r.text();
  } catch (e) { msg.textContent = e.message; }
};
$('cable-save').onclick = () => settings.save($('set-cable'), 'cabling', {uplinks: settings.uplinks()});
$('cable-import').onclick = () => { $('cable-file').value = ''; $('cable-file').click(); };
$('cable-file').onchange = async e => {
  const file = e.target.files[0];
  if (!file) return;
  const map = {...settings.s.topology};
  (await file.text()).replace(/^\uFEFF/, '').split(/\r?\n/).slice(1).forEach(l => {
    const [d, u] = l.split(/[,;]/).map(x => x.trim());
    if (d && !d.startsWith('#') && u !== undefined) map[d] = u;
  });
  settings.s.topology = map;
  settings.cabling();
  $('set-cable').querySelector('.err').textContent = 'Loaded. Check the list, then select Save.';
};
document.querySelector('#user-dlg [data-close]').onclick = () => $('user-dlg').close();
