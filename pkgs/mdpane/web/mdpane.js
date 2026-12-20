'use strict';
// Errors go to nvim's messages.
const report = (text) => fetch(`/log?msg=${encodeURIComponent(text)}`);
window.addEventListener('error', (e) => report(`${e.message} (${e.filename}:${e.lineno})`));
window.addEventListener('unhandledrejection', (e) => report(String(e.reason?.stack || e.reason)));
// Renders the buffer nvim streams over /events, and follows its cursor: the block under the
// cursor is marked and kept where the cursor is in the editor window. A click moves the cursor.

const md = window.markdownit({ html: true, linkify: true, breaks: true });

// Linear's collapsible sections: `+++ Title` (`>>> Title` in its editor) up to a lone `+++`.
md.block.ruler.before('fence', 'collapsible', (state, start, end, silent) => {
  if (state.sCount[start] - state.blkIndent >= 4) return false;
  const pos = state.bMarks[start] + state.tShift[start];
  const m = /^(\+\+\+|>>>)[ \t]+(\S.*)$/.exec(state.src.slice(pos, state.eMarks[start]));
  if (!m) return false;
  if (silent) return true;
  let close = start + 1;
  for (; close < end; close++) {
    const p = state.bMarks[close] + state.tShift[close];
    if (state.src.slice(p, state.eMarks[close]).trim() === m[1]) break;
  }
  const oldParent = state.parentType;
  const oldMax = state.lineMax;
  state.parentType = 'collapsible';
  const open = state.push('collapsible_open', 'details', 1);
  open.block = true;
  open.map = [start, Math.min(close + 1, end)];
  const level = (/^(#+)\s/.exec(m[2]) || [, ''])[1].length;
  open.attrSet('class', 'collapsible' + (level ? ` h${level}` : ''));
  state.push('summary_open', 'summary', 1).map = [start, start + 1];
  const title = state.push('inline', '', 0);
  title.content = m[2].replace(/^#+\s+/, '');
  title.map = [start, start + 1];
  title.children = [];
  state.push('summary_close', 'summary', -1);
  state.lineMax = close;
  state.md.block.tokenize(state, start + 1, close);
  state.push('collapsible_close', 'details', -1);
  state.parentType = oldParent;
  state.lineMax = oldMax;
  state.line = Math.min(close + 1, end);
  return true;
}, { alt: ['paragraph', 'reference', 'blockquote', 'list'] });

// Every block carries the source lines it spans.
md.core.ruler.push('source_lines', (state) => {
  for (const t of state.tokens) {
    if (t.map && t.nesting >= 0) {
      t.attrSet('data-line', String(t.map[0]));
      t.attrSet('data-end', String(t.map[1]));
    }
  }
});

const escape = (s) => s.replace(/[&<>"]/g, (c) => ({ '&': '&amp;', '<': '&lt;', '>': '&gt;', '"': '&quot;' })[c]);
const defaultFence = md.renderer.rules.fence;
md.renderer.rules.fence = (tokens, idx, options, env, self) => {
  const t = tokens[idx];
  if (t.info.trim() === 'mermaid') {
    return `<div class="mermaid" data-line="${t.map[0]}" data-end="${t.map[1]}" data-src="${escape(t.content)}"></div>\n`;
  }
  // On a wrapper: the token's lines would land on the inner <code>, out of a click's reach.
  return `<div class="fence" data-line="${t.map[0]}" data-end="${t.map[1]}">${defaultFence(tokens, idx, options, env, self)}</div>\n`;
};

// Linear's mentions, which browsers would read as unclosed elements.
function attrs(text) {
  const out = {};
  for (const m of text.matchAll(/([\w-]+)="([^"]*)"/g)) out[m[1]] = m[2];
  return out;
}
const users = {};
function linearTags(text) {
  return text
    .replace(/<issue\s([^>]*?)\/?>(?:<\/issue>)?/g, (_, a) => {
      const { label, href, id } = attrs(a);
      return `<a class="issue" href="${href || '#'}">${escape(label || id || 'issue')}</a>`;
    })
    .replace(/<user\s([^>]*?)\/?>(?:<\/user>)?/g, (_, a) => {
      const { id, label } = attrs(a);
      return `<span class="mention">@${escape(label || users[id] || 'user')}</span>`;
    })
    .replace(/<(document|project|initiative)\s([^>]*?)\/?>(?:<\/\1>)?/g, (_, kind, a) => {
      const { label, href, title } = attrs(a);
      return `<a class="issue" href="${href || '#'}">${escape(label || title || kind)}</a>`;
    });
}

// One rendered element per top-level block, so an edit only replaces the blocks it changed.
function blocks(text) {
  const env = {};
  const tokens = md.parse(linearTags(text), env);
  const groups = [];
  let depth = 0;
  let group = [];
  for (const t of tokens) {
    group.push(t);
    depth += t.nesting;
    if (depth === 0) {
      groups.push(group);
      group = [];
    }
  }
  return groups.map((g) => md.renderer.render(g, md.options, env));
}

const doc = document.getElementById('doc');
const status = document.getElementById('status');
const mermaidSvgs = new Map();
let mermaidCount = 0;
let mermaidReady = false;

function css(name) {
  return getComputedStyle(document.documentElement).getPropertyValue(name).trim();
}

function initMermaid() {
  mermaid.initialize({
    startOnLoad: false,
    securityLevel: 'loose',
    theme: 'base',
    fontFamily: css('--font'),
    themeVariables: {
      darkMode: true,
      background: css('--bg'),
      fontFamily: css('--font'),
      primaryColor: css('--surface'),
      primaryTextColor: css('--fg'),
      primaryBorderColor: css('--border'),
      secondaryColor: css('--surface2'),
      tertiaryColor: css('--surface'),
      lineColor: css('--muted'),
      textColor: css('--fg'),
      noteBkgColor: css('--surface2'),
      noteTextColor: css('--fg'),
      actorBkg: css('--surface'),
      actorBorder: css('--border'),
      actorTextColor: css('--fg'),
      signalColor: css('--fg'),
      signalTextColor: css('--fg'),
      labelBoxBkgColor: css('--surface'),
      labelTextColor: css('--fg'),
      loopTextColor: css('--fg'),
      edgeLabelBackground: css('--bg'),
    },
  });
  mermaidReady = true;
}

async function drawMermaid(el) {
  const src = el.dataset.src;
  const cached = mermaidSvgs.get(src);
  if (cached) {
    el.innerHTML = cached;
    diagramErrors.delete(+el.dataset.line);
    sendDiagnostics();
    return;
  }
  // Keep the last diagram while the source does not parse, as it does mid-edit.
  const last = el.dataset.last && mermaidSvgs.get(el.dataset.last);
  try {
    const { svg } = await mermaid.render(`mermaid-${++mermaidCount}`, src);
    mermaidSvgs.set(src, svg);
    if (el.dataset.src === src) el.innerHTML = svg;
    layoutNotes();
    diagramErrors.delete(+el.dataset.line);
  } catch (e) {
    const message = String(e.message || e).split('\n').slice(0, 3).join('\n');
    el.innerHTML = (last || '') + `<pre class="mermaid-error">${escape(message)}</pre>`;
    el.classList.toggle('stale', Boolean(last));
    // The diagram's own line numbers start after the fence.
    const at = /line (\d+)/.exec(message);
    const line = +el.dataset.line + (at ? +at[1] : 0);
    const full = String(e.message || e).split('\n').filter((l) => l.trim() && !/^[\s^~-]*$/.test(l));
    diagramErrors.set(+el.dataset.line, { line, message: `mermaid: ${full.slice(0, 4).join(' ⏵ ')}` });
  }
  sendDiagnostics();
}

// Diagrams that do not parse show in nvim as diagnostics on their line.
const diagramErrors = new Map();
let sentDiagnostics = '[]';
function sendDiagnostics() {
  const live = new Set(Array.from(doc.querySelectorAll('.mermaid'), (m) => +m.dataset.line));
  for (const start of diagramErrors.keys()) if (!live.has(start)) diagramErrors.delete(start);
  const list = JSON.stringify(Array.from(diagramErrors.values()));
  if (list === sentDiagnostics) return;
  sentDiagnostics = list;
  fetch(`/diagnostics?list=${encodeURIComponent(list)}`);
}

let rendered = [];
// Hosts whose images nvim fetches with credentials.
let proxied = new Set();
const openState = new Map();

function render(text) {
  const html = blocks(text);
  const old = Array.from(doc.children);
  // Remember which collapsibles were open, by title.
  for (const d of doc.querySelectorAll('details')) {
    openState.set(d.querySelector('summary')?.textContent, d.open);
  }
  for (let i = 0; i < html.length; i++) {
    if (rendered[i] === html[i] && old[i]) continue;
    const tpl = document.createElement('template');
    tpl.innerHTML = html[i].trim() || '<div></div>';
    const el = tpl.content.firstElementChild || document.createElement('div');
    const previous = old[i];
    for (const m of el.querySelectorAll('.mermaid')) {
      const before = previous?.querySelectorAll?.('.mermaid');
      if (before && before.length) m.dataset.last = before[0].dataset.src;
    }
    for (const img of el.querySelectorAll('img')) {
      if (proxied.has(new URL(img.src, location.href).host)) {
        img.src = `/proxy?url=${encodeURIComponent(img.src)}`;
      }
    }
    if (el.matches('.mermaid')) {
      if (previous?.matches?.('.mermaid')) el.dataset.last = previous.dataset.src;
    }
    for (const d of [el, ...el.querySelectorAll('details')].filter((x) => x.matches?.('details'))) {
      const title = d.querySelector('summary')?.textContent;
      if (openState.get(title)) d.open = true;
    }
    if (previous) doc.replaceChild(el, previous);
    else doc.appendChild(el);
    for (const m of [el, ...el.querySelectorAll('.mermaid')].filter((x) => x.matches?.('.mermaid'))) {
      if (mermaidReady) drawMermaid(m);
    }
  }
  while (doc.children.length > html.length) doc.lastElementChild.remove();
  rendered = html;
}

// The cursor: the innermost block holding its line.
let cursor = { line: 0, ratio: 0.3 };
let marked = null;
let autoOpened = new Set();
let userScrolled = false;

function blockAt(line) {
  let best = null;
  for (const el of doc.querySelectorAll('[data-line]')) {
    const start = +el.dataset.line;
    const end = +el.dataset.end;
    if (start <= line && line < end) best = el;
    else if (start > line) break;
  }
  return best;
}

function applyCursor(smooth) {
  const el = blockAt(cursor.line);
  if (marked && marked !== el) marked.classList.remove('cursor');
  for (const d of autoOpened) {
    if (!el || !d.contains(el)) {
      d.open = false;
      autoOpened.delete(d);
    }
  }
  marked = el;
  if (!el) return;
  el.classList.add('cursor');
  for (let d = el.parentElement; d && d !== doc; d = d.parentElement) {
    if (d.matches('details') && !d.open) {
      d.open = true;
      autoOpened.add(d);
    }
  }
  layoutNotes();
  if (userScrolled) return;
  const start = +el.dataset.line;
  const end = Math.max(+el.dataset.end, start + 1);
  const rect = el.getBoundingClientRect();
  const y = rect.top + window.scrollY + ((cursor.line - start) / (end - start)) * rect.height;
  // At the top of the file, the page's top too (the heading above the text).
  const top = start === 0 ? 0 : y - cursor.ratio * window.innerHeight;
  scrollDoc(Math.min(top, y - 0.1 * window.innerHeight), smooth);
}

let scrollTarget = null;
let ownScroll = false;
function scrollDoc(y, smooth) {
  y = Math.max(0, Math.min(y, document.documentElement.scrollHeight - window.innerHeight));
  if (!smooth) {
    ownScroll = true;
    window.scrollTo(0, y);
    return;
  }
  const first = scrollTarget === null;
  scrollTarget = y;
  if (!first) return;
  const step = () => {
    const d = scrollTarget - window.scrollY;
    if (Math.abs(d) < 1) {
      ownScroll = true;
      window.scrollTo(0, scrollTarget);
      scrollTarget = null;
      return;
    }
    ownScroll = true;
    window.scrollTo(0, window.scrollY + d * 0.35);
    requestAnimationFrame(step);
  };
  requestAnimationFrame(step);
}

window.addEventListener('scroll', () => {
  if (ownScroll) {
    ownScroll = false;
    return;
  }
  if (scrollTarget === null) userScrolled = true;
});

doc.addEventListener('click', (e) => {
  const a = e.target.closest('a');
  if (a) {
    e.preventDefault();
    fetch(`/open?url=${encodeURIComponent(a.href)}`);
    return;
  }
  if (e.target.closest('summary')) return;
  // A diagram opens over the whole pane at its own size, and closes on a second click.
  const diagram = e.target.closest('.mermaid');
  if (diagram) {
    diagram.classList.toggle('zoomed');
    return;
  }
  const el = e.target.closest('[data-line]');
  if (!el) return;
  // Within a block, the source line at the same height (a code block's lines).
  const start = +el.dataset.line;
  const span = Math.max(+el.dataset.end - start, 1);
  const rect = el.getBoundingClientRect();
  const offset = Math.floor(((e.clientY - rect.top) / Math.max(rect.height, 1)) * span);
  fetch(`/jump?line=${start + Math.min(Math.max(offset, 0), span - 1)}`);
});

// Review comments: their quotes marked in the text, their threads beside it.
const heading = document.getElementById('heading');
const notes = document.getElementById('notes');
let comments = [];

function showHeading(h) {
  heading.innerHTML = h
    ? `<div class="id">${escape(h.id || '')}${h.state ? ` · ${escape(h.state)}` : ''}</div><h1>${escape(h.title || '')}</h1>`
    : '';
}

function markQuote(root, quote) {
  const first = quote.split('\n')[0].trim();
  if (!first) return null;
  const walker = document.createTreeWalker(root, NodeFilter.SHOW_TEXT);
  for (let node = walker.nextNode(); node; node = walker.nextNode()) {
    const at = node.data.indexOf(first);
    if (at === -1) continue;
    const range = document.createRange();
    range.setStart(node, at);
    range.setEnd(node, at + first.length);
    const mark = document.createElement('mark');
    mark.className = 'quote';
    range.surroundContents(mark);
    return mark;
  }
  // Quotes across formatting: mark the block that holds the text.
  for (const el of root.querySelectorAll('[data-line]')) {
    if (el.textContent.includes(first) && !el.querySelector('[data-line]')) return el;
  }
  return null;
}

function decorate() {
  for (const m of doc.querySelectorAll('mark.quote')) m.replaceWith(...m.childNodes);
  notes.innerHTML = '';
  const placed = [];
  for (const c of comments) {
    const anchor = (c.quote && markQuote(doc, c.quote)) || blockAt(c.line || 0);
    if (!anchor) continue;
    const card = document.createElement('aside');
    card.className = 'note';
    card.innerHTML = c.thread
      .map((t) => {
        const [who, ...rest] = t.split(': ');
        return `<p><b>${escape(who)}</b> ${md.renderInline(rest.join(': '))}</p>`;
      })
      .join('');
    notes.appendChild(card);
    placed.push([anchor, card]);
  }
  layoutNotes(placed);
}

// The sections, the one under the cursor lit; `required` ones missing show as gaps to fill.
const outline = document.getElementById('outline');
let required = [];
function sections() {
  const found = [];
  for (const el of doc.querySelectorAll('h2, details.collapsible.h2 > summary')) {
    found.push({ name: el.textContent.trim(), line: +el.dataset.line });
  }
  return found;
}
function showOutline() {
  const found = sections();
  const names = new Set(found.map((s) => s.name.toLowerCase()));
  const missing = required.filter((r) => !names.has(r.toLowerCase()));
  if (found.length < 2 && !missing.length) {
    outline.innerHTML = '';
    return;
  }
  let current = null;
  for (const s of found) if (s.line <= cursor.line) current = s;
  outline.innerHTML =
    found
      .map((s) => `<a data-jump="${s.line}"${s === current ? ' class="here"' : ''}>${escape(s.name)}</a>`)
      .join('') + missing.map((m) => `<span class="missing">${escape(m)}</span>`).join('');
  outline.querySelector('.here')?.scrollIntoView({ block: 'nearest', inline: 'nearest' });
}
outline.addEventListener('click', (e) => {
  const a = e.target.closest('[data-jump]');
  if (a) fetch(`/jump?line=${a.dataset.jump}`);
});

let placedNotes = [];
function layoutNotes(placed = placedNotes) {
  placedNotes = placed;
  const box = doc.getBoundingClientRect();
  const margin = window.innerWidth - box.right;
  notes.classList.toggle('inline', margin < 240);
  let bottom = 0;
  const tops = new Map(placed.map(([anchor]) => [anchor, anchor.getBoundingClientRect().top]));
  placed.sort((a, b) => tops.get(a[0]) - tops.get(b[0]));
  for (const [anchor, card] of placed) {
    const r = anchor.getBoundingClientRect();
    const top = Math.max(r.top + window.scrollY, bottom + 8);
    card.style.top = `${top}px`;
    if (margin >= 240) {
      card.style.left = `${box.right + 16}px`;
      card.style.width = `${Math.min(margin - 32, 320)}px`;
    } else {
      card.style.left = '';
      card.style.width = '';
    }
    bottom = top + card.offsetHeight;
  }
}
// Images and diagrams loading move the text under the cards.
new ResizeObserver(() => layoutNotes()).observe(doc);

let lastText = null;
function connect() {
  const events = new EventSource('/events');
  events.onopen = () => {
    status.textContent = '';
  };
  events.onerror = () => {
    status.textContent = 'nvim is gone';
  };
  events.onmessage = (e) => {
    const msg = JSON.parse(e.data);
    if (msg.users) Object.assign(users, msg.users);
    if (msg.title) document.title = msg.title;
    if (msg.meta) {
      showHeading(msg.meta.heading);
      comments = msg.meta.comments || [];
      required = msg.meta.sections || [];
      const hosts = new Set(msg.meta.proxied || []);
      if ([...hosts].some((h) => !proxied.has(h)) && lastText !== null) {
        proxied = hosts;
        rendered = [];
        render(lastText);
      }
      proxied = hosts;
    }
    const textChanged = typeof msg.text === 'string' && msg.text !== lastText;
    if (textChanged) {
      lastText = msg.text;
      render(msg.text);
    }
    if (textChanged || msg.meta) decorate();
    if (textChanged || msg.meta || typeof msg.line === 'number') showOutline();
    if (typeof msg.line === 'number') {
      const moved = msg.line !== cursor.line;
      cursor = { line: msg.line, ratio: msg.ratio ?? cursor.ratio };
      if (moved) userScrolled = false;
      applyCursor(!textChanged);
    }
  };
}

document.fonts.ready.then(() => {
  initMermaid();
  for (const m of doc.querySelectorAll('.mermaid')) drawMermaid(m);
});
connect();
