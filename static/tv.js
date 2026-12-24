/* TV mode: one topic per screen, rotating, never scrolling.
   URL: /?tv=1&seconds=20&hours=24   Keys: ← → change, Space pause, T time range, Esc exit. */
const tv = {
  on: false, paused: false, index: 0, pages: [], seconds: 20, left: 20, window: null, known: null,

  init() {
    const q = new URLSearchParams(location.search);
    this.seconds = Math.min(300, Math.max(5, Number(q.get('seconds')) || 20));
    if (['1', '24', '168'].includes(q.get('hours'))) { $('range').value = q.get('hours'); loadTrends(); }
    $('tv-start').onclick = () => { this.start(); document.documentElement.requestFullscreen?.().catch(() => {}); };
    document.addEventListener('keydown', e => this.key(e));
    $('tvtabs').onclick = e => { const b = e.target.closest('button'); if (b) this.go(+b.dataset.page); };
    window.addEventListener('resize', () => this.update());
    setInterval(() => this.tick(), 1000);
    if (q.get('tv') === '1') this.start();
  },

  start() {
    this.on = true; this.index = 0; this.left = this.seconds;
    document.querySelector('nav [data-tab=dash]').click();
    document.body.classList.add('tv');
    $('tvbar').hidden = false;
    this.update();
  },

  stop() {
    this.on = false; mapBuilding = null;
    document.body.classList.remove('tv');
    $('tvbar').hidden = true;
    document.body.removeAttribute('style');
    document.body.removeAttribute('data-slide');
    document.querySelectorAll('.more').forEach(e => e.remove());
    document.querySelectorAll('tr[hidden]').forEach(r => r.hidden = false);
    if (this.window) drawCharts(this.window);
    if (data) render();
  },

  key(e) {
    if (!this.on) return;
    if (e.key === 'Escape') this.stop();
    else if (e.key === 'ArrowRight') this.go(this.index + 1);
    else if (e.key === 'ArrowLeft') this.go(this.index - 1);
    else if (e.key === ' ') { e.preventDefault(); this.paused = !this.paused; this.header(); }
    else if (e.key.toLowerCase() === 't') { const r = $('range'); r.selectedIndex = (r.selectedIndex + 1) % r.options.length; loadTrends(); }
  },

  tick() {
    if (!this.on) return;
    if (!this.paused && --this.left <= 0) this.go(this.index + 1);
    this.header();
  },

  go(i) {
    this.index = (i + this.pages.length) % this.pages.length;
    this.left = this.seconds;
    this.update();
  },

  /* Each slide is a composed screen: headline figures, then the detail behind them. */
  build() {
    const panels = {
      overview: ['p-kpis', 'p-status', 'p-rings', 'p-problems', 'p-matrix', 'p-down', 'p-ping', 'p-opened', 'p-types', 'p-bytype', 'p-feed'],
      map: ['p-kpis', 'p-map', 'p-site', 'p-status', 'p-feed'],
      availability: ['p-kpis', 'p-types', 'p-offenders', 'p-state', 'p-down', 'p-ping'],
      reliability: ['p-rel', 'p-heat', 'p-slow', 'p-rely'],
      incidents: ['p-kpis', 'p-sla', 'p-matrix', 'p-open', 'p-resolved', 'p-opened', 'p-feed']
    };
    const page = (slide, title, building) => ({slide, title, building, panels: panels[slide]});
    return [page('overview', 'Operations overview'),
      ...uniq((data?.devices ?? []).map(d => d.building)).map(b => page('map', 'Building ' + b, b)),
      page('availability', 'Availability & performance'), page('reliability', 'Reliability KPIs'), page('incidents', 'Incidents & SLA')];
  },

  update() {
    if (!this.on || !data) return;
    // A new root cause brings the overview forward.
    const down = new Set([...analyse(data.devices).byId.values()].filter(d => d.cause === d).map(d => d.id));
    if (this.known && [...down].some(id => !this.known.has(id))) { this.index = 0; this.left = this.seconds * 2; }
    this.known = down;

    this.pages = this.build();
    this.index = Math.min(this.index, this.pages.length - 1);
    const page = this.pages[this.index];
    this.fit();
    document.body.dataset.slide = page.slide;
    document.querySelectorAll('#dash .panel').forEach(el => el.classList.toggle('show', page.panels.includes(el.id)));
    mapBuilding = page.building ?? null;
    renderMap(data);
    renderSite(page.building ?? '');
    liveCharts(page.building ?? '');
    if (this.window) { drawCharts(this.window); offenders($('offenders'), this.window); }
    document.querySelectorAll('#dash .panel.show .body').forEach(b => this.trim(b));
    this.header();
  },

  /* Rows that do not fit are counted, never cut off silently. */
  trim(box) {
    box.querySelector(':scope > .more')?.remove();
    const rows = [...box.querySelectorAll('tr')].filter(r => !r.querySelector('th'));
    rows.forEach(r => r.hidden = false);
    if (box.scrollHeight <= box.clientHeight + 1) return;
    box.insertAdjacentHTML('beforeend', '<div class="more">+ more rows</div>');
    let hidden = 0;
    while (hidden < rows.length && box.scrollHeight > box.clientHeight + 1) rows[rows.length - ++hidden].hidden = true;
    box.lastChild.textContent = `+ ${hidden} more rows in the desktop view`;
  },

  /* Designed on a 1920 x 1080 canvas and scaled to whatever the screen is. */
  fit() {
    const k = Math.min(innerWidth / 1920, innerHeight / 1080);
    document.body.style.transform = `scale(${k})`;
    document.body.style.width = innerWidth / k + 'px';
    document.body.style.height = innerHeight / k + 'px';
  },

  header() {
    const page = this.pages[this.index];
    if (!page) return;
    $('tvtabs').innerHTML = this.pages.map((p, i) => `<button data-page="${i}" class="${i === this.index ? 'on' : ''}">${esc(p.title)}</button>`).join('');
    const stamp = t => new Date(t * 1000).toLocaleString('en-GB', {day: '2-digit', month: 'short', hour: '2-digit', minute: '2-digit'});
    const history = this.window ? `History: ${stamp(this.window.from)} → ${stamp(this.window.to)}` : 'Loading history…';
    const range = 'Live: ' + (data.updated ? new Date(data.updated * 1000).toLocaleTimeString('en-GB') : 'no data') + ' · ' + history;
    $('tvtime').textContent = range + (this.paused ? ' · PAUSED' : '');
    $('tvprogress').style.width = (100 * (1 - this.left / this.seconds)) + '%';
  }
};
