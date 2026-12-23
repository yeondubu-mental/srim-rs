/* Shared by index.html and presentation.html: language, theme, TeX subset -> MathML. */
(function () {
  'use strict';
  const root = document.documentElement, query = new URLSearchParams(location.search);
  const load = k => { try { return localStorage.getItem(k); } catch { return null; } };
  const save = (k, v) => { try { localStorage.setItem(k, v); } catch { /* private mode */ } };
  const listeners = [];

  function setLang(l, quiet) {
    root.lang = l === 'en' ? 'en' : 'ko';
    if (quiet) return;
    save('srim-lang', root.lang);
    const u = new URL(location.href); u.searchParams.set('lang', root.lang);
    try { history.replaceState(null, '', u); } catch { /* file:// in some browsers */ }
    sync(); listeners.forEach(f => f(root.lang));
  }
  function setTheme(t) { root.dataset.theme = t; save('srim-theme', t);
    const u = new URL(location.href);
    if (u.searchParams.has('theme')) { u.searchParams.set('theme', t); try { history.replaceState(null, '', u); } catch { /* file:// */ } }
    sync();
  }

  function sync() {
    document.querySelectorAll('[data-lang]').forEach(b => b.setAttribute('aria-pressed', b.dataset.lang === root.lang));
    document.querySelectorAll('[data-keep-lang]').forEach(a => {
      const [path, hash] = a.getAttribute('href').split('#');
      a.setAttribute('href', path.split('?')[0] + '?lang=' + root.lang + (hash ? '#' + hash : ''));
    });
    const title = root.dataset['title' + (root.lang === 'en' ? 'En' : 'Ko')];
    if (title) document.title = title;
  }

  // Before the first paint. The page may set data-theme-default="light".
  const dark = matchMedia('(prefers-color-scheme: dark)').matches;
  setLang(query.get('lang') || load('srim-lang') || ((navigator.language || 'ko').startsWith('ko') ? 'ko' : 'en'), true);
  root.dataset.theme = query.get('theme') || load('srim-theme') || root.dataset.themeDefault || (dark ? 'dark' : 'light');

  document.addEventListener('DOMContentLoaded', () => {
    document.addEventListener('click', e => {
      const l = e.target.closest('[data-lang]'); if (l) setLang(l.dataset.lang);
      if (e.target.closest('[data-theme-toggle]')) setTheme(root.dataset.theme === 'dark' ? 'light' : 'dark');
    });
    sync();
  });

  /* t('한국어', 'English') renders both; CSS shows one. */
  const t = (ko, en) => en === undefined || ko === en ? ko : `<span class="ko" lang="ko">${ko}</span><span class="en" lang="en">${en}</span>`;

  /* ---- TeX subset -> MathML ---- */
  const GREEK = { alpha: 'α', beta: 'β', gamma: 'γ', Delta: 'Δ', delta: 'δ', varepsilon: 'ε', Theta: 'Θ', theta: 'θ', mu: 'μ', nu: 'ν', pi: 'π', rho: 'ρ', sigma: 'σ', phi: 'φ', Phi: 'Φ', psi: 'ψ', Omega: 'Ω' };
  const OPS = { cdot: '·', times: '×', le: '≤', ge: '≥', ne: '≠', approx: '≈', to: '→', leftarrow: '←', Rightarrow: '⇒', infty: '∞', pm: '±', langle: '⟨', rangle: '⟩', int: '∫', sum: '∑', in: '∈', prime: '′' };
  const FUNCS = ['ln', 'exp', 'cos', 'sin', 'tan', 'atan', 'max', 'min'];
  const SPACE = { ',': '.17em', ';': '.28em', quad: '1em', qquad: '2em', '!': '0' };
  const esc = s => s.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;');

  function tex(src, inline) {
    const tok = src.match(/\\[A-Za-z]+|\\\\|\\.|\d+(?:\.\d+)?|\s+|./gu).filter(x => x.trim());
    let i = 0;
    const row = a => a.length === 1 ? a[0] : `<mrow>${a.join('')}</mrow>`;
    const raw = () => { let s = ''; if (tok[i++] !== '{') throw Error('{ expected: ' + src); while (tok[i] !== '}') s += tok[i++]; i++; return s; };
    const group = () => { if (tok[i] === '{') { i++; const r = row(list(x => x === '}')); i++; return r; } return atom(); };
    function atom() {
      const x = tok[i++];
      if (x === undefined) throw Error('unexpected end: ' + src);
      if (x === '{') { i--; return group(); }
      if (/^\d/.test(x)) return `<mn>${x}</mn>`;
      if (/^[A-Za-z]$/.test(x)) return `<mi>${x}</mi>`;
      if (x === "'") return '<mo>′</mo>';
      if (x === '-') return '<mo>−</mo>';
      if ('()[]|'.includes(x)) return `<mo stretchy="false">${x}</mo>`;
      if (x[0] !== '\\') return `<mo>${esc(x)}</mo>`;
      const c = x.slice(1);
      if (GREEK[c]) return `<mi>${GREEK[c]}</mi>`;
      if (FUNCS.includes(c)) return `<mi mathvariant="normal">${c}</mi><mspace width=".12em"></mspace>`;
      if (OPS[c]) return `<mo${/langle|rangle/.test(c) ? ' stretchy="false"' : ''}>${OPS[c]}</mo>`;
      if (SPACE[c]) return `<mspace width="${SPACE[c]}"></mspace>`;
      if (c === 'frac') { const a = group(), b = group(); return `<mfrac>${a}${b}</mfrac>`; }
      if (c === 'sqrt') return `<msqrt>${group()}</msqrt>`;
      if (c === 'bar') return `<mover accent="true">${group()}<mo>¯</mo></mover>`;
      if (c === 'text') return `<mtext>${esc(raw().replace(/~/g, '\u00a0'))}</mtext>`;
      if (c === 'left') { const l = tok[i++], a = list(y => y === '\\right'); i++; const r = tok[i++]; return `<mrow><mo stretchy="true">${l}</mo>${a.join('')}<mo stretchy="true">${r}</mo></mrow>`; }
      if (c === 'begin') {
        raw(); let cells = [[]], rows = [];
        for (;;) {
          const a = list(y => y === '&' || y === '\\\\' || y === '\\end'), s = tok[i++];
          cells.push(row(a));
          if (s !== '&') { rows.push(cells.slice(1)); cells = [[]]; }
          if (s === '\\end') { raw(); break; }
        }
        return `<mrow><mo stretchy="true">{</mo><mtable columnalign="left">${rows.map(r => `<mtr>${r.map(d => `<mtd>${d}</mtd>`).join('')}</mtr>`).join('')}</mtable></mrow>`;
      }
      throw Error('unknown \\' + c + ' in ' + src);
    }
    function list(stop) {
      const out = [];
      while (i < tok.length && !stop(tok[i])) {
        let a = atom(), sub, sup; const fn = a.startsWith('<mi mathvariant');
        while (tok[i] === '_' || tok[i] === '^') { const s = tok[i++]; const g = group(); if (s === '_') sub = g; else sup = g; }
        if (sub || sup) {
          // A function name carries a trailing space; the script belongs to the name.
          const [name, sp] = a.startsWith('<mi mathvariant') ? [a.slice(0, a.indexOf('</mi>') + 5), '<mspace width=".12em"></mspace>'] : [a, ''];
          a = (sub && sup ? `<msubsup>${name}${sub}${sup}</msubsup>` : sub ? `<msub>${name}${sub}</msub>` : `<msup>${name}${sup}</msup>`) + sp;
        }
        if (fn && out.length && !out[out.length - 1].startsWith('<mo')) out.push('<mspace width=".15em"></mspace>');
        out.push(a);
      }
      return out;
    }
    return `<math display="${inline ? 'inline' : 'block'}"${inline ? '' : ' displaystyle="true"'}>${row(list(() => false))}</math>`;
  }

  /* The five MAGIC steps of 0x467600; the closed form above eps = 10 (0x467921). */
  function magic(eps, B) {
    if (eps > 10) { const s2 = 1 / (1 + (1 + B + B * B) * (2 * eps * B) ** 2); return { closed: true, s2, theta: 2 * Math.asin(Math.sqrt(s2)) }; }
    const a = [.18175, .50986, .28022, .02817], b = [3.1998, .94229, .4029, .20162], c = [.99229, .011615, .0071222, 9.3066, 14.813];
    let x = B, V = 0, Vp = 0; const start = -2.7 * Math.log(eps * B);
    if (start >= B) { x = start; const again = -2.7 * Math.log(eps * x); if (again >= x) x = again; }
    const xs = [x];
    for (let n = 0; n < 14; n++) {
      if (x > 200) x = 200;
      const e = a.map((v, k) => v * Math.exp(-b[k] * x));
      V = e.reduce((p, q) => p + q) / x; Vp = -(V + e.reduce((p, q, k) => p + q * b[k], 0)) / x;
      const d = (B * B / x + V * x / eps - x) / (-B * B / (x * x) + (V + Vp * x) / eps - 1);
      x -= d; xs.push(x); if (Math.abs(d / x) < 3e-4) break;
    }
    const rho = -2 * (eps - V) / Vp, sq = Math.sqrt(eps), beta = (c[1] + sq) / (c[2] + sq), A = 2 * eps * (1 + c[0] / sq) * B ** beta;
    const G = (Math.sqrt(1 + A * A) - A) * (c[3] + eps) / (c[4] + eps), delta = (x - B) * A * G / (G + 1);
    const co = Math.min(1, (B + rho + delta) / (x + rho)), s2 = 1 - co * co;
    return { closed: false, xs, x, V, Vp, rho, delta, s2, theta: 2 * Math.acos(co) };
  }

  /* E_d in running text -> subscript. Leaves code, file names and identifiers alone. */
  const SUBS = /(?<![A-Za-z0-9_])([A-Za-zψερ])_(max|min|eff|last|low|[ldsrenU])(?![A-Za-z0-9_])/;
  function subs(root) {
    const w = document.createTreeWalker(root, NodeFilter.SHOW_TEXT), nodes = [];
    while (w.nextNode()) if (SUBS.test(w.currentNode.data) && !w.currentNode.parentNode.closest('pre,code,math,script,style')) nodes.push(w.currentNode);
    nodes.forEach(n => {
      const svg = n.parentNode.namespaceURI.endsWith('svg'), out = document.createDocumentFragment(), parts = n.data.split(new RegExp(SUBS, 'g'));
      const span = (s, dy, size) => { const e = document.createElementNS('http://www.w3.org/2000/svg', 'tspan'); e.setAttribute('dy', dy); if (size) e.setAttribute('style', 'font-size:' + size); e.textContent = s; return e; };
      for (let k = 0; k < parts.length; k += 3) {
        const text = parts[k] + (parts[k + 1] || '');
        if (text) out.append(svg && k ? span(text, '-.22em') : text);
        if (parts[k + 2]) { if (svg) out.append(span(parts[k + 2], '.3em', '.74em')); else { const e = document.createElement('sub'); e.textContent = parts[k + 2]; out.append(e); } }
      }
      n.replaceWith(out);
    });
  }

  window.SITE = { t, subs, tex, m: s => tex(s, true), magic, onLang: f => listeners.push(f), get lang() { return root.lang; } };
})();
