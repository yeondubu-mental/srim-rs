(function () {
  'use strict';
  const { t, onLang } = SITE, $ = id => document.getElementById(id), deck = $('deck'), N = SLIDES.length;
  deck.innerHTML = SLIDES.map((s, k) => {
    const foot = `<footer><span>${s.src ? t(...s.src) : ''}</span><b>${k + 1} / ${N}</b></footer>`;
    return `<div class="cell"><section class="slide ${s.cls || ''}" aria-label="${k + 1}">${s.cls === 'title' ? s.body : `${s.k ? `<p class="k ${s.s10 ? 's10' : ''}">${t(...s.k)}</p>` : ''}<h2>${t(...s.h)}</h2><div class="body">${s.body}</div>`}${foot}</section></div>`;
  }).join('');
  SITE.subs(deck);
  const slides = [...deck.querySelectorAll('.slide')], clamp = k => Math.max(0, Math.min(N - 1, k));
  let cur = clamp((parseInt(location.hash.slice(1), 10) || 1) - 1), grid = false, timer;

  function fit() {
    const w = innerWidth, h = innerHeight, z = Math.min(w / 1920, h / 1080);
    slides.forEach(s => {
      if (grid) { s.style.transform = `scale(${s.parentNode.clientWidth / 1920})`; }
      else s.style.transform = `translate(${(w - 1920 * z) / 2}px,${(h - 1080 * z) / 2}px) scale(${z})`;
    });
  }
  function show(k) {
    cur = clamp(k);
    slides.forEach((s, i) => { s.classList.toggle('on', i === cur); s.setAttribute('aria-hidden', !grid && i !== cur); });
    $('count').textContent = `${cur + 1} / ${N}`; $('prog').style.width = (cur + 1) / N * 100 + '%';
    try { history.replaceState(null, '', location.pathname + location.search + '#' + (cur + 1)); } catch { /* file:// */ }
  }
  function overview(on) {
    grid = on; document.body.classList.toggle('grid', on); document.body.classList.toggle('one', !on); fit(); show(cur);
    if (on) slides[cur].parentNode.scrollIntoView({ block: 'center' }); else scrollTo(0, 0);
  }
  const wake = () => { document.body.classList.add('awake'); clearTimeout(timer); timer = setTimeout(() => document.body.classList.remove('awake'), 1800); };

  addEventListener('keydown', e => {
    if (e.ctrlKey || e.metaKey || e.altKey) return;
    if (e.target.closest('button,a') && (e.key === ' ' || e.key === 'Enter')) return;
    const act = { ArrowRight: 1, ArrowDown: 1, PageDown: 1, ' ': e.shiftKey ? -1 : 1, ArrowLeft: -1, ArrowUp: -1, PageUp: -1 }[e.key];
    if (act) show(cur + act);
    else if (e.key === 'Home') show(0); else if (e.key === 'End') show(N - 1);
    else if (e.key === 'g' || e.key === 'G') overview(!grid);
    else if (e.key === 'Escape' || e.key === 'Enter') { if (!grid) return; overview(false); }
    else if (e.key === 'p' || e.key === 'P') print();
    else return;
    e.preventDefault();
    if (grid && act) slides[cur].parentNode.scrollIntoView({ block: 'nearest' });
  });
  deck.addEventListener('click', e => {
    if (e.target.closest('a')) return;
    const c = e.target.closest('.cell');
    if (grid) { if (c) { cur = [...deck.children].indexOf(c); overview(false); } }
    else if (!String(getSelection())) show(cur + (e.clientX < innerWidth * .25 ? -1 : 1));
  });
  let x0 = null;
  addEventListener('touchstart', e => { x0 = e.touches[0].clientX; }, { passive: true });
  addEventListener('touchend', e => { const d = e.changedTouches[0].clientX - x0; if (!grid && Math.abs(d) > 50) show(cur + (d < 0 ? 1 : -1)); });
  $('bprev').onclick = () => show(cur - 1); $('bnext').onclick = () => show(cur + 1); $('bgrid').onclick = () => overview(!grid); $('bprint').onclick = () => print();
  addEventListener('mousemove', wake); addEventListener('resize', fit); addEventListener('hashchange', () => show((parseInt(location.hash.slice(1), 10) || 1) - 1));
  onLang(() => show(cur));
  overview(false); wake();
})();
