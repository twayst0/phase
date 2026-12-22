// Spoken answers (v1.7): what is said, and telling phase's own voice from the user's.
import { normSpeech } from './store.svelte';

/** An answer as somebody would say it: no markdown, no addresses, no pictures; long ones end at a
 *  sentence (the card has all of it). */
export function speakable(text: string, max = 520): string {
  let t = text
    .replace(/```[\s\S]*?```/g, ' ')
    .replace(/\[([^\]]+)\]\([^)]*\)/g, '$1')
    .replace(/\bhttps?:\/\/(?:www\.)?([^\s/]+)\S*/g, '$1')
    .replace(/[*_`#>|~]+/g, ' ')
    .replace(/^\s*[-•·]\s+/gm, '')
    .replace(/[\p{Extended_Pictographic}\u{FE0F}\u{200D}]/gu, '')
    .replace(/\s*\n+\s*/g, m => (/\n/.test(m) ? '. ' : ' '))
    .replace(/([.!?:;,…])\.\s/g, '$1 ')
    .replace(/\s+/g, ' ')
    .trim();
  if (t.length > max) {
    const cut = t.slice(0, max);
    const end = Math.max(cut.lastIndexOf('. '), cut.lastIndexOf('! '), cut.lastIndexOf('? '));
    t = end > max * 0.4 ? cut.slice(0, end + 1) : cut.slice(0, cut.lastIndexOf(' ')) + '…';
  }
  return t;
}

/** One sentence after the other ("1.740" is not the end of one). */
export const sentences = (t: string): string[] => (t.match(/[^]+?(?:[.!?…]+(?=\s|$)|$)\s*/g) || [t]).map(b => b.trim()).filter(Boolean);

const alike = (a: string, b: string): boolean => {
  if (a === b) return true;
  const n = Math.min(a.length, b.length);
  if (n < 4) return false;
  let k = 0;
  while (k < n && a[k] === b[k]) k++;
  return k >= Math.max(4, Math.ceil(Math.max(a.length, b.length) * 0.6));
};

/** The microphone hears the loudspeaker: what is left of `heard` without the words phase is
 *  saying itself (`said`). "saat on yedi otuz dur" while it says "Saat on yedi otuz" → "dur". */
export function withoutEcho(heard: string, said: string): string {
  const raw = heard.split(/\s+/).filter(Boolean);
  const h = raw.map(w => normSpeech(w).replace(/ /g, ''));
  const s = normSpeech(said).split(' ').filter(Boolean);
  if (!h.length || !s.length) return heard;
  const hit: boolean[] = [];
  let at = -1;
  for (const w of h) {
    if (!w) { hit.push(true); continue; }
    // on from the last word that matched; the first one may be anywhere
    let j = -1;
    const to = at < 0 ? s.length : Math.min(s.length, at + 8);
    for (let k = at + 1; k < to; k++) if (alike(w, s[k])) { j = k; break; }
    if (j < 0 && at >= 0 && w.length >= 5) for (let k = 0; k < s.length; k++) if (alike(w, s[k])) { j = k; break; }
    hit.push(j >= 0);
    if (j >= 0) at = j;
  }
  // the longest beginning that is mostly its own words
  let end = 0, n = 0;
  hit.forEach((x, i) => { if (x) { n++; if (n / (i + 1) >= 0.55) end = i + 1; } });
  return raw.slice(end).join(' ');
}
