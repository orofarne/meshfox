import assert from 'node:assert/strict';
import { readFileSync } from 'node:fs';
import test from 'node:test';
import vm from 'node:vm';

const script = readFileSync(new URL('../../site-template-paper/copy.js', import.meta.url), 'utf8');

function setup({ clipboard = true, fallback = true, build } = {}) {
  let selected = '';
  let restoredFocus = false;
  let written;
  let reset;
  class Element {
    constructor(tag) { this.tagName = tag; this.children = []; this.listeners = {}; this.attrs = {}; this.className = ''; }
    get classList() { return { contains: name => this.className.split(' ').includes(name) }; }
    append(...children) { children.forEach(child => { this.children.push(child); child.parentElement = this; }); }
    get previousElementSibling() { const all = this.parentElement.children; return all[all.indexOf(this) - 1] ?? null; }
    // A tag name, or `.class`.
    querySelector(tag) {
      for (const child of this.children) {
        if (child.tagName === tag || (tag[0] === '.' && child.classList.contains(tag.slice(1)))) return child;
        const found = child.querySelector(tag);
        if (found) return found;
      }
      return null;
    }
    replaceWith(other) { const p = this.parentElement; p.children[p.children.indexOf(this)] = other; other.parentElement = p; }
    setAttribute(name, value) { this.attrs[name] = value; }
    addEventListener(name, callback) { this.listeners[name] = callback; }
    remove() { this.parentElement.children = this.parentElement.children.filter(child => child !== this); }
    select() { selected = this.value; }
    focus() { restoredFocus = true; }
    style = {};
  }
  const body = new Element('body');
  const pre = new Element('pre');
  const code = new Element('code');
  code.className = 'language-python';
  const original = 'def example():\n    return "<literal>"\n';
  code.textContent = original;
  pre.append(code);
  if (build) build({ body, pre, create: (tag, className = '') => Object.assign(new Element(tag), { className }) });
  else body.append(pre);
  const active = new Element('button');
  const context = {
    HTMLElement: Element,
    document: {
      body, activeElement: active,
      querySelectorAll: () => [pre],
      createElement: tag => new Element(tag),
      execCommand: command => { assert.equal(command, 'copy'); written = selected; return fallback; },
    },
    navigator: { clipboard: clipboard ? { writeText: async text => { written = text; } } : undefined },
    window: { getSelection: () => null },
    clearTimeout() {},
    setTimeout(callback) { reset = callback; return 1; },
  };
  vm.runInNewContext(script, context);
  return {
    body, code, pre, original,
    button: body.querySelector('button'),
    status: () => pre.parentElement.children[0].children[1].textContent,
    written: () => written,
    reset: () => reset(),
    focused: () => restoredFocus,
    rerun: () => vm.runInNewContext(script, context),
  };
}

test('copies the original source exactly after highlighting changes the DOM, then resets feedback', async () => {
  const view = setup();
  view.code.textContent = 'different highlighted DOM';
  await view.button.listeners.click();
  assert.equal(view.written(), view.original);
  assert.equal(view.status(), 'Copied');
  assert.equal(view.button.attrs['aria-label'], 'Code copied');
  assert.equal(view.button.disabled, false);
  view.reset();
  assert.equal(view.button.attrs['aria-label'], 'Copy code');
  assert.equal(view.status(), '');
});

test('local HTTP fallback copies the same source and restores focus', async () => {
  const view = setup({ clipboard: false });
  await view.button.listeners.click();
  assert.equal(view.written(), view.original);
  assert.equal(view.status(), 'Copied');
  assert.equal(view.focused(), true);
  assert.equal(view.body.querySelector('textarea'), null);
});

test('reports failure honestly and leaves the button available for retry', async () => {
  const view = setup({ clipboard: false, fallback: false });
  await view.button.listeners.click();
  assert.equal(view.status(), 'Copy failed');
  assert.equal(view.button.disabled, false);
  assert.equal(view.button.attrs['aria-label'], 'Try copying code again');
});

test('controls remain outside the scrollable pre and initialization does not duplicate them', () => {
  const view = setup();
  assert.equal(view.pre.querySelector('button'), null);
  assert.equal(view.pre.parentElement.querySelector('button'), view.button);
  view.rerun();
  assert.equal(view.body.children.length, 1);
  assert.equal(view.pre.parentElement.children.length, 2);
});

test("a saved result's status moves into the toolbar and only its output is copied", async () => {
  let status;
  const view = setup({
    build: ({ body, pre, create }) => {
      const result = create('div', 'mesh-result');
      status = create('p', 'mesh-result-status');
      result.append(status, pre); body.append(result);
    },
  });
  const [toolbar] = view.pre.parentElement.children;
  assert.equal(toolbar.children[0], status);
  assert.equal(view.button.attrs['aria-label'], 'Copy output');
  await view.button.listeners.click();
  assert.equal(view.written(), view.original);
  assert.equal(view.button.attrs['aria-label'], 'Output copied');
});

test("a rich result's stderr keeps its name in the toolbar", () => {
  let name;
  const view = setup({
    build: ({ body, pre, create }) => {
      const result = create('div', 'mesh-result mesh-result-rich');
      name = create('p', 'mesh-result-stream');
      pre.className = 'mesh-stderr';
      result.append(create('p', 'mesh-result-status'), name, pre); body.append(result);
    },
  });
  assert.equal(view.pre.parentElement.children[0].children[0], name);
  assert.equal(view.button.attrs['aria-label'], 'Copy output');
});
