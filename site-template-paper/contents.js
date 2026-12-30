// On-page contents for exported canvases and ordinary Markdown documents.
(() => {
  function sectionEntry(section) {
    const heading = section.querySelector(':scope > summary, :scope > h2');
    if (!heading) return null;
    const label = heading.querySelector('.section-label');
    const index = heading.querySelector('.section-number');
    const plainHeading = heading.cloneNode(true);
    plainHeading.querySelector('.section-number')?.remove();
    return { id: section.id, label: (label?.textContent ?? plainHeading.textContent).trim(), index: index?.textContent ?? '', depth: Number(/depth-(\d+)/.exec(section.className)?.[1] ?? 1), element: section, heading };
  }

  // Gives the heading an id to link to, unless it has one.
  function ensureId(heading) {
    if (heading.id) return;
    const slug = heading.textContent.trim().toLowerCase().normalize('NFKC')
      .replace(/[^\p{L}\p{N}_-]+/gu, '-').replace(/^-|-$/g, '') || 'section';
    const base = 'heading-' + slug;
    let id = base;
    let suffix = 2;
    while (document.getElementById(id)) {
      id = base + '-' + suffix;
      suffix += 1;
    }
    heading.id = id;
  }

  function headingEntries(article) {
    const counts = [0, 0, 0, 0, 0];
    return Array.from(article.querySelectorAll('.node-body h2, .node-body h3, .node-body h4, .node-body h5, .node-body h6'), heading => {
      const depth = Number(heading.tagName.slice(1)) - 1;
      counts[depth - 1] += 1;
      counts.fill(0, depth);
      ensureId(heading);
      return { id: heading.id, label: heading.textContent.trim(), index: counts.slice(0, depth).map(n => n || 1).join('.'), depth, element: heading, heading };
    });
  }

  const article = document.querySelector('.paper > article');
  if (!article) return;
  const title = article.querySelector('h1');
  if (!title || document.querySelector('.contents-launcher')) return;
  const sections = Array.from(article.querySelectorAll('.section'));
  const launcher = document.createElement('button');
  launcher.type = 'button';
  launcher.className = 'contents-launcher';
  launcher.setAttribute('aria-expanded', 'false');
  launcher.setAttribute('aria-controls', 'contents-panel');
  launcher.setAttribute('aria-haspopup', 'dialog');
  launcher.innerHTML = '<svg width="18" height="18" viewBox="0 0 24 24" fill="none" stroke="currentColor" stroke-width="1.6" aria-hidden="true"><path d="M8 6h13M8 12h13M8 18h13M3 6h1M3 12h1M3 18h1"/></svg><span>Contents</span>';
  const panel = document.createElement('dialog');
  panel.className = 'contents-panel';
  panel.id = 'contents-panel';
  panel.setAttribute('aria-labelledby', 'contents-heading');
  panel.innerHTML = '<header class="contents-header"><div class="contents-heading"><h2 id="contents-heading">Contents</h2><p></p></div><button type="button" class="contents-close" aria-label="Close contents">×</button></header><nav aria-label="Contents"><ol class="contents-list"></ol></nav>';
  panel.querySelector('.contents-heading p').textContent = title.textContent;
  const list = panel.querySelector('ol');
  // Root and all node sections, in authored document order, like web UI.
  const entries = [{ id: article.id, label: 'Overview', index: '00', depth: 0, element: article, heading: title }];
  entries.push(...sections.map(sectionEntry).filter(Boolean));
  // A plain .md page is one root node: use its body headings as contents.
  if (!sections.length) entries.push(...headingEntries(article));
  // A page with no subdivisions has nothing to navigate between.
  if (entries.length < 2) return;
  document.body.classList.add('has-contents');

  function revealEntry(entry, focus = false) {
    for (let parent = entry.element; parent; parent = parent.parentElement) {
      if (parent instanceof HTMLDetailsElement) parent.open = true;
    }
    if (focus) {
      if (entry.heading.tagName !== 'SUMMARY' && !entry.heading.hasAttribute('tabindex')) entry.heading.tabIndex = -1;
      entry.heading.focus({ preventScroll: true });
    }
    entry.element.scrollIntoView({ block: 'start' });
  }

  const links = new Map();
  for (const entry of entries) {
    const item = document.createElement('li');
    const link = document.createElement('a');
    link.href = '#' + encodeURIComponent(entry.id);
    link.dataset.depth = String(Math.min(3, entry.depth));
    const index = document.createElement('span');
    index.className = 'contents-index'; index.textContent = entry.index;
    const label = document.createElement('span'); label.textContent = entry.label;
    link.append(index, label); item.append(link); list.append(item);
    links.set(entry.id, link);
    link.addEventListener('click', event => {
      event.preventDefault();
      closePanel(false);
      revealEntry(entry, true);
      if (location.hash !== link.hash) history.pushState(null, '', link.hash);
      update();
    });
  }
  document.body.append(launcher, panel);
  const mobile = matchMedia('(max-width: 600px)');
  let previousOverflow = '';
  function closePanel(restoreFocus = true) {
    if (!panel.open) return;
    panel.close();
    document.documentElement.style.overflow = previousOverflow;
    launcher.setAttribute('aria-expanded', 'false');
    if (restoreFocus) launcher.focus({ preventScroll: true });
  }
  function openPanel() {
    previousOverflow = document.documentElement.style.overflow;
    if (mobile.matches) { panel.showModal(); document.documentElement.style.overflow = 'hidden'; }
    else panel.show();
    launcher.setAttribute('aria-expanded', 'true');
    update();
    const active = panel.querySelector('[aria-current="location"]');
    active?.focus({ preventScroll: true });
    active?.scrollIntoView({ block: 'nearest' });
  }
  launcher.addEventListener('click', () => panel.open ? closePanel() : openPanel());
  panel.querySelector('.contents-close').addEventListener('click', () => closePanel());
  panel.addEventListener('cancel', event => { event.preventDefault(); closePanel(); });
  document.addEventListener('keydown', event => { if (event.key === 'Escape') closePanel(); });
  document.addEventListener('pointerdown', event => {
    if (panel.open && !panel.contains(event.target) && !launcher.contains(event.target)) closePanel();
  });
  panel.addEventListener('click', event => {
    if (event.target !== panel || !mobile.matches) return;
    const r = panel.getBoundingClientRect();
    if (event.clientY < r.top || event.clientY > r.bottom) closePanel();
  });
  mobile.addEventListener('change', () => closePanel());
  addEventListener('beforeprint', () => closePanel(false));
  // Inside a collapsed section, so not on screen.
  function isCollapsed(element) {
    for (let parent = element.parentElement; parent && parent !== article; parent = parent.parentElement) {
      if (parent instanceof HTMLDetailsElement && !parent.open) return true;
    }
    return false;
  }
  let activeId = '';
  function update() {
    let active = entries[0];
    for (const entry of entries.slice(1)) {
      if (!isCollapsed(entry.element) && entry.heading.getBoundingClientRect().top <= 80) active = entry;
    }
    if (active.id === activeId) return;
    activeId = active.id;
    for (const [id, link] of links) {
      if (id === activeId) link.setAttribute('aria-current', 'location');
      else link.removeAttribute('aria-current');
    }
    if (panel.open) links.get(activeId)?.scrollIntoView({ block: 'nearest' });
  }
  let frame = 0;
  addEventListener('scroll', () => {
    if (!frame) frame = requestAnimationFrame(() => { frame = 0; update(); });
  }, { passive: true });
  addEventListener('resize', update);
  article.addEventListener('toggle', update, true);
  function restoreHash() {
    let id;
    try { id = decodeURIComponent(location.hash.slice(1)); } catch { return; }
    const entry = entries.find(entry => entry.id === id);
    if (entry) revealEntry(entry);
    update();
  }
  addEventListener('hashchange', restoreHash);
  restoreHash();
})();
