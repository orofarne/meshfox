import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import vm from 'node:vm';

// Run the actual shipped classic scripts against the small DOM surface they
// use. No currentScript or palette flag is supplied: each entry owns its theme.
function renderBundle(template, readyState = 'complete') {
  const codes = [
    ['python', '# comment\ndef greet(name):\n    return "<img src=x>" + str(42)\n'],
    ['bash', 'echo "hello"\n'],
    ['meshfox', '<!-- meshfox:node id="example" -->\n'],
    ['starlark', 'def f(x):\n    return x + 1\n'],
    ['unregistered-language', 'keep <this> unchanged\n'],
  ].map(([language, textContent]) => ({
    className: `language-${language}`, textContent,
    innerHTML: 'original', classList: new Set(),
  }));
  let onReady;
  const document = {
    readyState,
    querySelectorAll: () => codes,
    addEventListener(name, callback) {
      assert.equal(name, 'DOMContentLoaded');
      onReady = callback;
    },
    createElement(name) {
      assert.equal(name, 'div');
      return {
        innerHTML: '',
        querySelector(selector) {
          assert.equal(selector, 'code');
          const code = this.innerHTML.match(/<code[^>]*>([\s\S]*)<\/code>/);
          return code ? { innerHTML: code[1] } : null;
        },
      };
    },
  };
  const path = new URL(`../../${template}/highlight.js`, import.meta.url);
  vm.runInNewContext(readFileSync(path, 'utf8'), { document });
  return { codes, ready: () => onReady?.() };
}

for (const template of ['site-template', 'site-template-archive', 'site-template-paper']) {
  test(`${template}: standalone bundle highlights shared languages with its own themes`, () => {
    const { codes } = renderBundle(template);
    for (const code of codes.slice(0, 4)) {
      assert.ok(code.classList.has('highlighted'), code.className);
      assert.match(code.innerHTML, /--shiki-light:.*--shiki-dark:/);
    }
    // Source code must stay escaped when inserted as markup.
    assert.ok(!codes[0].innerHTML.includes('<img'));
    assert.match(codes[0].innerHTML, /(?:&lt;|&#x0*3c;|&#0*60;)img src=x(?:&gt;|>)/i);
    assert.equal(codes[4].innerHTML, 'original');
    assert.equal(codes[4].classList.size, 0);
    const inks = template === 'site-template-paper'
      ? ['#79526c', '#d4b6cd'] : ['#d73a49', '#f97583'];
    for (const ink of inks) assert.ok(codes[0].innerHTML.toLowerCase().includes(ink), ink);
  });

  test(`${template}: waits for DOM readiness when loaded before the code blocks`, () => {
    const { codes, ready } = renderBundle(template, 'loading');
    assert.equal(codes[0].innerHTML, 'original');
    ready();
    assert.ok(codes[0].classList.has('highlighted'));
  });
}
