// Keep controls outside <pre>, so they stay reachable while code scrolls.
(() => {
  const copyIcon = '<svg viewBox="0 0 24 24" width="20" height="20" fill="none" stroke="currentColor" stroke-width="1.6" aria-hidden="true"><path d="M8 7V5a2 2 0 0 1 2-2h9a2 2 0 0 1 2 2v10a2 2 0 0 1-2 2h-3"/><rect x="3" y="7" width="13" height="14" rx="2"/></svg>';
  const checkIcon = '<svg viewBox="0 0 24 24" width="20" height="20" fill="none" stroke="currentColor" stroke-width="1.8" stroke-linecap="round" stroke-linejoin="round" aria-hidden="true"><path d="m5 12 4 4L19 6"/></svg>';

  async function copy(text) {
    try {
      await navigator.clipboard.writeText(text);
      return true;
    } catch {
      // Local HTTP previews may not expose the modern clipboard API.
      const active = document.activeElement;
      const selection = window.getSelection();
      const ranges = selection ? Array.from({ length: selection.rangeCount }, (_, i) => selection.getRangeAt(i).cloneRange()) : [];
      const area = document.createElement('textarea');
      area.value = text;
      area.readOnly = true;
      area.style.cssText = 'position:fixed;top:0;left:0;opacity:0;font-size:16px';
      document.body.append(area);
      area.select();
      let copied = false;
      // Deprecated, but the only way to copy where navigator.clipboard is missing.
      try { copied = document.execCommand('copy'); } catch { /* Unsupported browser. */ } // NOSONAR
      area.remove();
      if (active instanceof HTMLElement) active.focus({ preventScroll: true });
      if (selection) {
        selection.removeAllRanges();
        ranges.forEach(range => selection.addRange(range));
      }
      return copied;
    }
  }

  for (const pre of document.querySelectorAll('.node-body pre')) {
    const code = pre.querySelector('code');
    if (!code || pre.parentElement.classList.contains('code-block')) continue;
    // Capture the source before syntax highlighting changes its markup.
    const source = code.textContent ?? '';
    const wrap = document.createElement('div');
    wrap.className = 'code-block';
    const toolbar = document.createElement('div');
    toolbar.className = 'code-toolbar';
    const language = document.createElement('span');
    language.className = 'code-language';
    language.textContent = /(?:^|\s)language-([^\s]+)/.exec(code.className)?.[1] ?? '';
    const feedback = document.createElement('span');
    feedback.className = 'copy-feedback';
    feedback.setAttribute('role', 'status');
    const button = document.createElement('button');
    button.type = 'button';
    button.className = 'copy-code';
    button.innerHTML = copyIcon;
    button.setAttribute('aria-label', 'Copy code');
    button.title = 'Copy code';
    toolbar.append(language, feedback, button);
    pre.replaceWith(wrap);
    wrap.append(toolbar, pre);

    let timer;
    button.addEventListener('click', async () => {
      clearTimeout(timer);
      button.disabled = true;
      const copied = await copy(source);
      button.disabled = false;
      button.innerHTML = copied ? checkIcon : copyIcon;
      feedback.textContent = copied ? 'Copied' : 'Copy failed';
      button.setAttribute('aria-label', copied ? 'Code copied' : 'Try copying code again');
      timer = setTimeout(() => {
        button.innerHTML = copyIcon;
        button.setAttribute('aria-label', 'Copy code');
        feedback.textContent = '';
      }, 2000);
    });
  }
})();
