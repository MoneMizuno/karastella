(() => {
  const still = matchMedia('(prefers-reduced-motion: reduce)').matches;
  // 標題：載入後像歌詞一樣逐字變色一次，最後只留最末幾個字（data-keep）
  for (const h of document.querySelectorAll('[data-sing]')) {
    const text = h.textContent, keep = [...text].length - h.dataset.keep, marks = h.dataset.sing;
    h.setAttribute('aria-label', text);
    h.textContent = '';
    const cs = [];
    for (const ch of marks) {
      if (ch === '｜') { h.append(document.createElement('wbr')); continue; }
      const s = document.createElement('span'); s.className = 'c' + (cs.length >= keep ? ' keep' : ''); s.textContent = ch; s.setAttribute('aria-hidden', 'true'); h.append(s); cs.push(s);
    }
    const each = Math.min(170, 2900 / cs.length);
    if (!still) { cs.forEach((s, i) => setTimeout(() => s.classList.add('on'), 500 + i * each)); setTimeout(() => cs.slice(0, keep).forEach((s, i) => setTimeout(() => s.classList.remove('on'), i * each / 4)), 1500 + cs.length * each); }
  }
  // 桌面歌詞：照每個字的時間變色，循環
  const span = (cls, text) => { const s = document.createElement('span'); s.className = cls; s.textContent = text; s.dataset.t = text; return s; };
  const shows = [];
  for (const box of document.querySelectorAll('[data-ktv]')) {
    const row = document.createElement('span'); row.className = 'row';
    let at = 500; const units = [];
    for (const [t, d, rt] of JSON.parse(box.dataset.ktv)) {
      const base = span('u', t), all = [base];
      if (rt) {
        const w = document.createElement('span'), o = document.createElement('span'), r = span('u', rt);
        w.className = 'r'; o.className = 'over'; o.append(r); w.append(o, base); all.push(r); row.append(w); row.classList.add('ruby');
      } else row.append(base);
      units.push({ all, at, d }); at += d;
    }
    box.append(row);
    for (const [k, cls] of [['next', 'row next'], ['tr', 'row tr']]) if (box.dataset[k]) { const r = document.createElement('span'); r.className = cls; r.append(span('u', box.dataset[k])); box.append(r); }
    const show = { box, units, loop: at + 1600, seen: false };
    const paint = ms => { for (const u of units) { const p = Math.max(0, Math.min(1, (ms - u.at) / u.d)) * 100; for (const s of u.all) s.style.setProperty('--p', p.toFixed(1) + '%'); } };
    show.paint = paint; paint(500 + (at - 500) * .55); shows.push(show);
  }
  if (still) return;
  const io = new IntersectionObserver(es => es.forEach(e => { const s = shows.find(x => x.box === e.target); if (s) { s.seen = e.isIntersecting; s.t0 = null; } }));
  shows.forEach(s => io.observe(s.box));
  const tick = now => { for (const s of shows) if (s.seen) { s.t0 ??= now - 500 - (s.loop - 2100) * .55; s.paint((now - s.t0) % s.loop); } requestAnimationFrame(tick); };
  requestAnimationFrame(tick);
})();
