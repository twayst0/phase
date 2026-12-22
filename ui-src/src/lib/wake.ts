// "Hey …" (v1.5): the words that wake phase while it is not listening, and what a sentence that
// begins with them asks for. The recognizer writes names the way it hears them ("phase" → "feyz",
// "faz", "face"), so they are compared by sound, and by the spellings learned in the settings.

/** Lower case, Turkish letters → a–z, everything else a space. */
export function plain(t: string): string {
  return t
    .toLocaleLowerCase('tr')
    .normalize('NFD')
    .replace(/[\u0300-\u036f]/g, '')
    .replace(/ı/g, 'i').replace(/ğ/g, 'g').replace(/ş/g, 's').replace(/ç/g, 'c').replace(/ö/g, 'o').replace(/ü/g, 'u')
    .replace(/[^a-z0-9]+/g, ' ')
    .trim();
}

/** One word by its sound: ph → f, w → v, x → ks, z / soft c → s, doubled letters once. */
export function sound(w: string): string {
  return w
    .replace(/ph/g, 'f').replace(/sch|sh|ch/g, 's').replace(/ck|q/g, 'k').replace(/x/g, 'ks').replace(/w/g, 'v')
    .replace(/c(?=[eiy])/g, 's').replace(/c/g, 'j').replace(/z/g, 's').replace(/th/g, 't')
    .replace(/(.)\1+/g, '$1');
}
const bones = (s: string) => s.replace(/[aeiouy]/g, '');

function distance(a: string, b: string): number {
  let prev = Array.from({ length: b.length + 1 }, (_, i) => i);
  for (let i = 1; i <= a.length; i++) {
    const cur = [i];
    for (let j = 1; j <= b.length; j++) cur[j] = Math.min(prev[j] + 1, cur[j - 1] + 1, prev[j - 1] + (a[i - 1] === b[j - 1] ? 0 : 1));
    prev = cur;
  }
  return prev[b.length];
}

/** Do two names sound alike? */
export function alike(heard: string, name: string): boolean {
  if (heard === name) return true;
  const a = sound(heard.replace(/ /g, '')), b = sound(name.replace(/ /g, ''));
  if (!a || !b) return false;
  if (a === b) return true;
  const d = distance(a, b), n = Math.max(a.length, b.length);
  if (n >= 5 && d / n <= 0.34) return true;
  // the same consonants in the same order, vowels misheard ("feyz" / "faz" / "face")
  const x = bones(a), y = bones(b);
  if (x.length >= 2 && x === y && Math.abs(a.length - b.length) <= 2) return true;
  return n >= 7 && d / n <= 0.42 && x[0] === y[0];
}

const HEY = new Set(['hey', 'hay', 'ey', 'he', 'hei', 'heey', 'hej', 'hey hey', 'hi', 'ay']);

/** The words after "hey <name>", in the user's own spelling; null = phase was not called.
 *  Only at the start of what was said (a word or two before it are fine): a film in the
 *  background says a lot. `heard`: spellings learned when the user said it in the settings. */
export function called(text: string, name: string, heard: string[] = []): string | null {
  const own = text.trim().split(/\s+/).filter(w => plain(w));
  const words = own.map(plain);
  const names = [name, ...heard].map(plain).filter(Boolean);
  for (let i = 0; i < Math.min(words.length, 4); i++) {
    // "heyfeyz" in one word
    const glued = /^(hey|hay)(.{3,})$/.exec(words[i]);
    if (glued && names.some(n => alike(glued[2], n))) return own.slice(i + 1).join(' ');
    if (!HEY.has(words[i])) continue;
    for (const n of names) {
      const k = n.split(' ').length;
      // a name of one word may be heard as two and the other way round
      for (const len of [k, k + 1, k - 1]) {
        if (len < 1 || i + 1 + len > words.length) continue;
        if (alike(words.slice(i + 1, i + 1 + len).join(' '), n)) return own.slice(i + 1 + len).join(' ').replace(/^[\s,.;:!?-]+/, '');
      }
    }
  }
  return null;
}

/** What the recognizer wrote when the user said "hey <name>" in the settings: the name's spelling
 *  without the "hey" ('' = nothing usable). */
export function learned(text: string): string {
  const w = text.trim().split(/\s+/).filter(x => plain(x));
  if (w.length > 1 && HEY.has(plain(w[0]))) w.shift();
  return w.length && w.length <= 3 ? plain(w.join(' ')) : '';
}
