/* Draws CHARTS (charts.js) as SVG, fills the inspector and drives the ion 1 stepper. */
(function () {
  'use strict';
  const { t, tex, magic, onLang } = SITE, $ = id => document.getElementById(id);
  const CW = 226, RH = 100, NW = 182, NH = 58, DW = 192, DH = 78, PAD = 20;
  const NODES = {}, ELS = {};
  let current = null, step = 0;

  const pair = (v, f) => Array.isArray(v) ? `<g class="ko">${f(v[0])}</g><g class="en">${f(v[1])}</g>` : f(v);
  const lines = (x, y, s) => { const a = s.split('\n'); return `<text x="${x}" y="${y}">${a.map((l, k) => `<tspan x="${x}" y="${y + (k - (a.length - 1) / 2) * 17 + 4.5}">${l.replace(/</g, '&lt;')}</tspan>`).join('')}</text>`; };

  function shape(k, x, y, w, h) {
    const l = x - w / 2, r = x + w / 2, a = y - h / 2, b = y + h / 2;
    if (k === 'term') return `<rect class="s" x="${l}" y="${a}" width="${w}" height="${h}" rx="${h / 2}"/>`;
    if (k === 'dec') return `<path class="s" d="M${l} ${y}L${l + 26} ${a}H${r - 26}L${r} ${y}L${r - 26} ${b}H${l + 26}Z"/>`;
    if (k === 'io') return `<path class="s" d="M${l + 14} ${a}H${r}L${r - 14} ${b}H${l}Z"/>`;
    if (k === 'doc') return `<path class="s" d="M${l} ${a}H${r}V${b - 5}Q${x + w / 4} ${b - 14} ${x} ${b - 5}T${l} ${b - 5}Z"/>`;
    const rect = `<rect class="s" x="${l}" y="${a}" width="${w}" height="${h}" rx="3"/>`;
    return k === 'sub' ? rect + `<path class="sideline" d="M${l + 7} ${a}V${b}M${r - 7} ${a}V${b}"/>` : rect;
  }

  function draw(c) {
    const pos = {}; let cols = 0, rows = 0;
    c.nodes.forEach(n => { cols = Math.max(cols, n.c + 1); rows = Math.max(rows, n.r + 1); });
    c.nodes.forEach(n => { const d = n.k === 'dec'; pos[n.id] = { x: PAD + n.c * CW + CW / 2, y: PAD + n.r * RH + RH / 2, w: d ? DW : NW, h: d ? DH : NH }; });
    const W = PAD * 2 + cols * CW, H = PAD * 2 + rows * RH;
    let out = '';
    (c.groups || []).forEach(g => {
      const x = PAD + g.at[0] * CW + 2, y = PAD + g.at[1] * RH - 4;
      out += `<g class="grp"><rect x="${x}" y="${y}" width="${(g.at[2] - g.at[0] + 1) * CW - 4}" height="${(g.at[3] - g.at[1] + 1) * RH + 6}" rx="10"/>${pair(g.t, s => `<text x="${x + 12}" y="${y - 6}">${s}</text>`)}</g>`;
    });
    let labels = '';
    c.edges.forEach(([from, to, lab, route = 's']) => {
      const p = pos[from], q = pos[to], up = q.y < p.y, right = q.x > p.x;
      if (!p || !q) throw Error(`edge ${from} > ${to}`);
      const pv = p.y + (up ? -1 : 1) * p.h / 2, qv = q.y + (up ? 1 : -1) * q.h / 2, ph = p.x + (right ? 1 : -1) * p.w / 2, qh = q.x + (right ? -1 : 1) * q.w / 2;
      let d, lx, ly, anchor = 'start';
      if (route === 's' && p.x === q.x) { d = `M${p.x} ${pv}V${qv}`; lx = p.x - 7; ly = pv + (up ? -9 : 15); anchor = 'end'; }
      else if (route === 's') { d = `M${ph} ${p.y}H${qh}`; lx = (ph + qh) / 2; ly = p.y - 7; anchor = 'middle'; }
      else if (route === 'hv') { d = `M${ph} ${p.y}H${q.x}V${qv}`; lx = ph + (right ? 5 : -5); ly = p.y - 7; anchor = right ? 'start' : 'end'; }
      else if (route === 'vh') { d = `M${p.x} ${pv}V${q.y}H${qh}`; lx = p.x + 7; ly = pv + (up ? -9 : 15); }
      else if (route === 'vhv') { const m = (pv + qv) / 2; d = `M${p.x} ${pv}V${m}H${q.x}V${qv}`; lx = p.x + 7; ly = pv + 14; }
      else if (route === 'hvh') { const m = (ph + qh) / 2; d = `M${ph} ${p.y}H${m}V${q.y}H${qh}`; lx = ph + 5; ly = p.y - 7; }
      else { // 'L' or 'R', with an optional distance: around the outside
        const s = route[0] === 'L' ? -1 : 1, o = +route.slice(1) || 18, edge = s < 0 ? Math.min(p.x - p.w / 2, q.x - q.w / 2) - o : Math.max(p.x + p.w / 2, q.x + q.w / 2) + o;
        d = `M${p.x + s * p.w / 2} ${p.y}H${edge}V${q.y}H${q.x + s * q.w / 2}`; lx = p.x + s * (p.w / 2 + 4); ly = p.y - 8; anchor = s < 0 ? 'end' : 'start';
      }
      out += `<path class="e" d="${d}" marker-end="url(#arrow)"/>`;
      if (lab) labels += `<g class="el">${pair(lab, s => `<text x="${lx}" y="${ly}" text-anchor="${anchor}">${s}</text>`)}</g>`;
    });
    out += labels;
    c.nodes.forEach(n => {
      const p = pos[n.id]; let tags = '', right = p.x + p.w / 2 - 6;
      (n.tags || []).slice().reverse().forEach(g => { const w = g.length * 6.6 + 9; tags += `<g class="tag ${g === 'S10' ? 's10' : ''}"><rect x="${right - w}" y="${p.y - p.h / 2 - 9}" width="${w}" height="16" rx="8"/><text x="${right - w / 2}" y="${p.y - p.h / 2 + 3}" style="text-anchor:middle">${g}</text></g>`; right -= w + 3; });
      out += `<g class="n ${n.k}" data-id="${n.id}" tabindex="0" role="button">${shape(n.k, p.x, p.y, p.w, p.h)}${pair(n.t, s => lines(p.x, p.y, s))}${tags}</g>`;
    });
    return `<svg width="${W}" viewBox="0 0 ${W} ${H}">${out}</svg>`;
  }

  /* ---- numbers ---- */
  const ST = AR.steps, BIG = ST.reduce((a, s, k) => s.T > ST[a].T ? k : a, 0);
  const f = (v, d = 4) => v === 0 ? '0' : Math.abs(v) >= 1e5 || Math.abs(v) < 1e-3 ? v.toExponential(d - 1).replace('e+', 'e') : String(+v.toPrecision(d));
  const eV = v => v >= 1000 ? f(v / 1000, 5) + ' keV' : f(v, 4) + ' eV';
  const deg = v => f(v * 180 / Math.PI) + '°';
  const ctx = { C: AR.C, f, eV, deg, magic };

  /* ---- inspector ---- */
  const block = b => {
    if (b.m) return `<div class="eq">${tex(b.m)}</div>`;
    if (b.c) return `<pre>${t(...[].concat(b.c))}</pre>`;
    if (b.w) return `<div class="warn ${b.w === 'S10' ? 's10' : ''}"><b>${b.w}</b>${t(...b.p)}</div>`;
    if (b.x) return `<div class="val"><b>${t('Ar 100 keV → Si', 'Ar 100 keV → Si')}</b><span>${t(...b.x)}</span></div>`;
    return `<p>${t(...b.p)}</p>`;
  };
  function live(n) {
    if (!n.live) return '';
    const s = ST[step], v = n.live(s, ctx);
    return v ? `<div class="val"><b>${t(`이온 1, 충돌 ${step + 1}`, `Ion 1, collision ${step + 1}`)}</b><pre>${Array.isArray(v) ? t(...v) : v}</pre></div>` : '';
  }
  function select(id, open) {
    const n = NODES[id]; if (!n) return;
    current = id;
    document.querySelectorAll('.n.sel').forEach(e => e.classList.remove('sel'));
    ELS[id].classList.add('sel');
    const name = v => v.replace(/\n/g, ' ').replace(/</g, '&lt;');
    $('ptitle').innerHTML = (Array.isArray(n.t) ? t(name(n.t[0]), name(n.t[1])) : name(n.t)) + (n.a ? `<small>${n.a}</small>` : '');
    $('pbody').innerHTML = live(n) + n.d.map(block).join('');
    SITE.subs($('panel'));
    if (open) $('panel').classList.add('open');
  }
  function show(k) {
    step = Math.max(0, Math.min(ST.length - 1, k)); const s = ST[step];
    $('step').value = step + 1;
    $('stat').textContent = `${String(step + 1).padStart(3)}/172  E ${eV(s.Es)}  x ${f(s.x)} Å  T ${eV(s.T)}  Θ ${deg(2 * Math.asin(Math.sqrt(s.s2)))}`;
    document.querySelectorAll('.n.live').forEach(e => e.classList.remove('live'));
    PATH(s, step, ctx).forEach(id => { if (!ELS[id]) throw Error('path ' + id); ELS[id].classList.add('live'); });
    const dot = $('here'); if (dot) { const [x, y] = xy(s); dot.setAttribute('cx', x); dot.setAttribute('cy', y); }
    if (current) select(current);
  }

  /* ---- trajectory of ion 1, x against z ---- */
  const TX = x => 46 + x / 1700 * 830, TY = z => 176 - (z + 60) / 520 * 160, xy = s => [TX(s.x).toFixed(1), TY(s.z).toFixed(1)];
  function track() {
    const hits = ST.filter(s => s.T >= 15).map(s => { const [x, y] = xy(s); return `<circle cx="${x}" cy="${y}" r="${(1.6 + Math.log10(s.T / 15) * 2.1).toFixed(1)}" fill="var(--warn)" fill-opacity=".65"/>`; }).join('');
    const ax = [0, 400, 800, 1200, 1600].map(v => `<text x="${TX(v)}" y="196" text-anchor="middle">${v}</text><path d="M${TX(v)} 176v-5" stroke="var(--muted)"/>`).join('') + [0, 200, 400].map(v => `<text x="40" y="${TY(v) + 4}" text-anchor="end">${v}</text><path d="M46 ${TY(v)}h5" stroke="var(--muted)"/>`).join('');
    return `<svg viewBox="0 0 900 214" style="font:11.5px var(--sans);fill:var(--muted)">${ax}<path d="M46 16V176H884" fill="none" stroke="var(--muted)"/>
      <text x="884" y="211" text-anchor="end">x (Å)</text><text x="52" y="18">z (Å)</text>
      <polyline points="${TX(0)},${TY(0)} ${ST.map(s => xy(s).join()).join(' ')}" fill="none" stroke="var(--ink)" stroke-width="1.5"/>${hits}
      <circle id="here" r="7" fill="none" stroke="var(--accent)" stroke-width="3"/></svg>`;
  }

  /* ---- MAGIC calculator ---- */
  function calcHTML() {
    return `<div class="box calc"><label>ε <input type="range" id="ce" min="-3" max="3" step="0.02" value="0"><output id="ceo"></output></label><label>B <input type="range" id="cb" min="-2" max="1" step="0.02" value="0"><output id="cbo"></output></label><div class="res" id="cres"></div></div>`;
  }
  function calc() {
    const e = 10 ** $('ce').value, b = 10 ** $('cb').value, r = magic(e, b);
    $('ceo').textContent = f(e); $('cbo').textContent = f(b);
    $('cres').innerHTML = r.closed
      ? t('ε > 10: 닫힌 식', 'ε > 10: closed form') + `\nsin²(Θ/2) = ${f(r.s2)}   Θ = ${deg(r.theta)}`
      : t('ε ≤ 10: Newton 반복', 'ε ≤ 10: Newton iteration') + `\nx = ${r.xs.map(v => f(v, 6)).join(' → ')}\nρ = ${f(r.rho)}   Δ = ${f(r.delta)}   sin²(Θ/2) = ${f(r.s2)}   Θ = ${deg(r.theta)}`;
  }

  /* ---- page ---- */
  const sw = k => `<svg width="34" height="20" viewBox="0 0 34 20"><g class="n ${k}">${shape(k, 17, 10, 32, 17).replace(/26/g, '9')}</g></svg>`;
  $('legend').innerHTML = [['term', '시작·끝', 'start, end'], ['proc', '계산', 'calculation'], ['dec', '분기', 'decision'], ['sub', '다른 흐름도에서 자세히', 'detailed in another chart'], ['doc', '파일·집계', 'file, tally'], ['io', '입력', 'input']]
    .map(([k, ko, en]) => `<span class="k">${k === 'dec' ? '<svg width="34" height="20"><g class="n dec"><path class="s" d="M1 10L8 2H26L33 10L26 18H8Z"/></g></svg>' : sw(k)}${t(ko, en)}</span>`).join('');

  CHARTS.forEach((c, k) => {
    const s = document.createElement('section'); s.id = c.id;
    s.innerHTML = `<h2>${k + 1}. ${t(...c.title)}</h2><p>${t(...c.lead)}</p>` + (c.id === 'ion' ? `<div class="box track">${track()}</div>` : '') + (c.nodes ? `<div class="box">${draw(c)}</div>` : '') + (c.id === 'magic' ? calcHTML() : '') + (c.html ? c.html() : '');
    $('main').append(s);
    $('nav').insertAdjacentHTML('beforeend', `<a href="#${c.id}">${k + 1} ${t(...c.short)}</a>`);
    (c.nodes || []).forEach(n => { if (NODES[n.id]) throw Error('duplicate ' + n.id); NODES[n.id] = n; ELS[n.id] = s.querySelector(`[data-id="${n.id}"]`); });
  });
  document.querySelector('main svg').insertAdjacentHTML('afterbegin', '<defs><marker id="arrow" viewBox="0 0 10 10" refX="9" refY="5" markerWidth="7" markerHeight="7" orient="auto-start-reverse"><path d="M0 0L10 5L0 10z" fill="var(--muted)"/></marker></defs>');

  const tags = {}; Object.values(NODES).forEach(n => (n.tags || []).forEach(g => (tags[g] = tags[g] || []).push(n.id)));
  $('errs').innerHTML = `<b>${t('오류 위치', 'Where the errors are')}</b>` + Object.keys(tags).sort((a, b) => (a[0] === 'S') - (b[0] === 'S') || a.slice(1) - b.slice(1)).map(g => `<button data-tag="${g}" class="${g === 'S10' ? 's10' : ''}">${g === 'S10' ? t('S10 · 2026년 12월에 새로 확인', 'S10 · found in December 2026') : g}</button>`).join('');
  const turn = {};
  const go = id => { select(id, true); ELS[id].scrollIntoView({ block: 'center', inline: 'center' }); };
  document.addEventListener('click', e => {
    const n = e.target.closest('main .n'); if (n) return select(n.dataset.id, true);
    const g = e.target.closest('[data-tag]'); if (g) { const l = tags[g.dataset.tag]; turn[g.dataset.tag] = ((turn[g.dataset.tag] ?? -1) + 1) % l.length; go(l[turn[g.dataset.tag]]); }
  });
  $('main').addEventListener('keydown', e => { const n = e.target.closest('.n'); if (n && (e.key === 'Enter' || e.key === ' ')) { e.preventDefault(); select(n.dataset.id, true); } });
  $('step').oninput = e => show(e.target.value - 1); $('prev').onclick = () => show(step - 1); $('next').onclick = () => show(step + 1); $('big').onclick = () => show(BIG);
  $('pclose').onclick = () => $('panel').classList.remove('open');
  ['ce', 'cb'].forEach(i => $(i).oninput = calc);
  const names = () => Object.entries(ELS).forEach(([id, e]) => { const v = NODES[id].t; e.setAttribute('aria-label', (Array.isArray(v) ? v[SITE.lang === 'en' ? 1 : 0] : v).replace(/\n/g, ' ')); });
  onLang(names); names(); calc(); show(0);
  SITE.subs($('main'));
  if (window.initBench) initBench();
  select(CHARTS[0].nodes[0].id);
  if (location.hash) { const h = document.querySelector(location.hash); if (h) h.scrollIntoView(); }
})();
