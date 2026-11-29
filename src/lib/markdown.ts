// Notes → Markdown (export, notes.md) and → HTML (rich-text copy). Mirrors storage::notes_markdown.
import type { Notes } from '../types.ts';

export interface NotesHeadings {
  summary: string;
  keyPoints: string;
  decisions: string;
  actionItems: string;
  openQuestions: string;
  participants: string;
}

export function notesToMarkdown(n: Notes, h: NotesHeadings): string {
  const out: string[] = [`# ${n.title}`, ''];
  out.push(n.participants.length ? `${n.date} · ${h.participants}: ${n.participants.join(', ')}` : n.date, '');
  if (n.summary) out.push(`## ${h.summary}`, '', n.summary, '');
  const list = (title: string, items: string[]) => {
    if (!items.length) return;
    out.push(`## ${title}`, '', ...items.map((i) => `- ${i}`), '');
  };
  list(h.keyPoints, n.keyPoints);
  list(h.decisions, n.decisions);
  if (n.actionItems.length) {
    out.push(`## ${h.actionItems}`, '');
    for (const a of n.actionItems) {
      const extra = [a.owner, a.due].filter(Boolean).join(', ');
      out.push(`- [${a.done ? 'x' : ' '}] ${a.text}${extra ? ` — ${extra}` : ''}`);
    }
    out.push('');
  }
  list(h.openQuestions, n.openQuestions);
  return out.join('\n').trimEnd() + '\n';
}

const esc = (s: string) => s.replace(/&/g, '&amp;').replace(/</g, '&lt;').replace(/>/g, '&gt;').replace(/"/g, '&quot;');

/** Clean semantic HTML that pastes well into mail, Docs, Notion and Word. */
export function notesToHtml(n: Notes, h: NotesHeadings): string {
  const parts: string[] = [`<h1>${esc(n.title)}</h1>`];
  parts.push(`<p>${esc(n.date)}${n.participants.length ? ` · ${esc(h.participants)}: ${esc(n.participants.join(', '))}` : ''}</p>`);
  if (n.summary) parts.push(`<h2>${esc(h.summary)}</h2>`, `<p>${esc(n.summary)}</p>`);
  const list = (title: string, items: string[]) => {
    if (items.length) parts.push(`<h2>${esc(title)}</h2>`, `<ul>${items.map((i) => `<li>${esc(i)}</li>`).join('')}</ul>`);
  };
  list(h.keyPoints, n.keyPoints);
  list(h.decisions, n.decisions);
  if (n.actionItems.length) {
    parts.push(
      `<h2>${esc(h.actionItems)}</h2>`,
      `<ul>${n.actionItems
        .map((a) => {
          const extra = [a.owner, a.due].filter(Boolean).join(', ');
          const text = `${a.done ? '☑' : '☐'} ${esc(a.text)}${extra ? ` — <em>${esc(extra)}</em>` : ''}`;
          return `<li>${a.done ? `<s>${text}</s>` : text}</li>`;
        })
        .join('')}</ul>`,
    );
  }
  list(h.openQuestions, n.openQuestions);
  return parts.join('\n');
}

/** Minimal Markdown for chat answers: paragraphs, - / * / 1. lists, [ ] checkboxes, **bold**. */
export type Block = { kind: 'p'; text: string } | { kind: 'ul' | 'ol'; items: { text: string; check?: boolean }[] };

export function parseBlocks(md: string): Block[] {
  const blocks: Block[] = [];
  for (const chunk of md.replace(/\r/g, '').split(/\n{2,}/)) {
    const lines = chunk.split('\n').filter((l) => l.trim());
    if (!lines.length) continue;
    let para: string[] = [];
    let list: Block | null = null;
    const flushPara = () => {
      if (para.length) blocks.push({ kind: 'p', text: para.join('\n') });
      para = [];
    };
    for (const line of lines) {
      const ul = line.match(/^\s*[-*•]\s+(?:\[( |x|X)\]\s+)?(.*)$/);
      const ol = line.match(/^\s*\d+[.)]\s+(.*)$/);
      if (ul || ol) {
        flushPara();
        const kind = ul ? 'ul' : 'ol';
        if (!list || list.kind !== kind) {
          list = { kind, items: [] };
          blocks.push(list);
        }
        if (list.kind === 'ul' || list.kind === 'ol') {
          list.items.push(ul ? { text: ul[2], check: ul[1] === undefined ? undefined : ul[1].toLowerCase() === 'x' } : { text: ol![1] });
        }
      } else {
        list = null;
        para.push(line);
      }
    }
    flushPara();
  }
  return blocks;
}
