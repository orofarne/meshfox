// Reveal a linked node and its folded ancestors before navigating to it.
(() => {
  // Treat the canonical site's absolute URLs as local even in a preview.
  const siteOrigins = new Set([location.origin]);
  const canonical = document.querySelector('link[rel="canonical"]');
  if (canonical) {
    try { siteOrigins.add(new URL(canonical.href).origin); } catch { /* Invalid metadata. */ }
  }
  for (const link of document.querySelectorAll('a[href]')) {
    let url;
    try { url = new URL(link.getAttribute('href'), document.baseURI); } catch { continue; }
    const external = /^https?:$/.test(url.protocol) && !siteOrigins.has(url.origin);
    if (external) {
      link.target = '_blank';
      link.relList.add('noopener', 'noreferrer');
    } else {
      link.removeAttribute('target');
      link.relList.remove('noopener', 'noreferrer');
    }
  }

  function revealHash() {
    let id;
    try { id = decodeURIComponent(location.hash.slice(1)); } catch { return; }
    if (!id) return;
    const target = document.getElementById(id);
    if (!target) return;
    for (let node = target; node; node = node.parentElement) {
      if (node instanceof HTMLDetailsElement) node.open = true;
    }
    target.scrollIntoView();
  }
  window.addEventListener('hashchange', revealHash);
  revealHash();
  window.addEventListener('beforeprint', () => {
    document.querySelectorAll('details:not([open])').forEach(node => {
      node.dataset.printClosed = 'true'; node.open = true;
    });
  });
  window.addEventListener('afterprint', () => {
    document.querySelectorAll('details[data-print-closed]').forEach(node => {
      node.open = false; delete node.dataset.printClosed;
    });
  });
  if (document.querySelector('pre > code[class*="language-"]')) {
    const load = () => {
      const script = document.createElement('script');
      script.src = 'highlight.js'; document.body.appendChild(script);
    };
    if ('requestIdleCallback' in window) window.requestIdleCallback(load);
    else window.setTimeout(load, 0);
  }
})();
