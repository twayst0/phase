// The one store: every piece of UI state lives here and changes only through the methods below.
// The run lifecycle is an explicit state machine (RUN_NEXT); the mic has its own (MIC_NEXT).

import { setSystem, actLabel, codeText, t, type Key, type Lang } from './i18n';
import { host } from './host';
import { called, learned } from './wake';
import { sentences, speakable, withoutEcho } from './speak';
import { base, ownWords, tagOf, type Own } from './langs';
import { Recorder, Segmenter, transcribe, utteranceWav, type MicError } from './voice';

export type Run = 'idle' | 'running' | 'paused' | 'done' | 'error' | 'stopped';
export type Mic = 'off' | 'arming' | 'listening' | 'transcribing';
export type Conn = 'connecting' | 'online' | 'offline';
export type Menu = null | 'connector' | 'settings';
export type SettingsTab = 'agent' | 'commands' | 'brain' | 'live' | 'general' | 'voice' | 'look' | 'storage';
export interface Storage { conversations: number; bytes: number; removed?: { conversations: number; bytes: number } }
export type LogoMode = 'idle' | 'meter' | 'think' | 'work' | 'settle' | 'error';

const RUN_NEXT: Record<Run, Run[]> = {
  idle: ['running'],
  running: ['paused', 'done', 'error', 'stopped'],
  paused: ['running', 'done', 'error', 'stopped'],
  done: ['running', 'idle'],
  error: ['running', 'idle'],
  stopped: ['running', 'idle'],
};
const MIC_NEXT: Record<Mic, Mic[]> = {
  off: ['arming'],
  arming: ['listening', 'off'],
  listening: ['transcribing', 'off'],
  transcribing: ['off'],
};

export interface Step {
  n: number;
  kind: string;
  label: string;
  status: 'live' | 'ok' | 'fail' | 'skip';
  ms?: number;
  note?: string;
}

export interface Connector { id: string; label: string; available: boolean; detail: string; model: string; kind: string; path: string }
export interface ModelOpt { id: string; label: string }
export interface ModelsInfo { list: ModelOpt[]; selected: string; recommended: string; error: string; loading: boolean }
export interface UsageItem { label: string; remaining_pct: number | null; used_pct: number | null; resets_at: string | null; resets_in_s: number | null; detail: string }
export interface UsageInfo { items: UsageItem[]; note: string; error: string; updated_at: number; loading: boolean; received: number }
export interface SetupInfo { action: string; state: string; detail: string }
export interface TestCheck { id: string; ok: boolean | null; detail: string }
export interface TestInfo { checks: TestCheck[]; done: boolean }
export interface Confirm { id: string; label: string; reason: string }
export interface Result { status: string; text: string; code: string; steps: number; ms: number }
export interface VoiceInfo { state: string; pct?: number; stage?: string; code?: string; message?: string; size_mb?: number }
export interface Shot { id: number; name: string; path: string; w: number; h: number; copied: boolean; of: string; thumb: string }
export interface Toast { id: number; text: string; kind: 'info' | 'ok' | 'warn' | 'error' }

type Ev = Record<string, any>;

const qs = new URLSearchParams(location.search);
export const TEST = qs.get('test') === '1';
const TEST_NO_BROWSER = qs.get('stt') === 'off';
const TOKEN = qs.get('t') || '';

const store = (key: string, v?: string): string | null => {
  try {
    if (v === undefined) return localStorage.getItem('phase.' + key);
    localStorage.setItem('phase.' + key, v);
  } catch { /* storage unavailable */ }
  return null;
};

// ── spoken words (hands-free) ──
/** The language that is spoken (phase 1): Turkish has its own i, and the finer rules below (is it a
 *  task, is the sentence over?) are about Turkish; every other language has its few words in
 *  langs.ts and is taken as it is said. */
let spoken = 'tr';
let own: Own = { stop: [], yes: [], no: [], hush: [], deaf: [] };
export function setSpoken(tag: string): void {
  const l = base(tag || 'tr');
  if (l === spoken) return;
  spoken = l;
  own = l === 'tr' ? { stop: [], yes: [], no: [], hush: [], deaf: [] } : ownWords(l, normSpeech);
}
export const isTurkish = (): boolean => spoken === 'tr';
/** Lowercase by the rules of the language, no punctuation, single spaces. */
export function normSpeech(t: string): string {
  return (spoken === 'tr' || spoken === 'az' ? t.toLocaleLowerCase('tr') : t.toLowerCase().replace(/i\u0307/g, 'i')).replace(/[.,!?;:"“”‘’'…()\[\]¿¡。、，！？؟،-]+/g, ' ').replace(/\s+/g, ' ').trim();
}
/** Whole utterances: the ones of the table plus the spoken language's own. */
const set = (...w: string[]) => new Set(w.map(normSpeech));
const also = (s: Set<string>, k: keyof Own) => ({ has: (n: string) => s.has(n) || own[k].includes(n) });
const FILLERS = set('alo', 'hı', 'hım', 'hm', 'hmm', 'ı', 'ıı', 'ııı', 'e', 'ee', 'eee', 'şey', 'aa', 'ah', 'oh', 'uh', 'um', 'hey', 'efendim', 'evet evet');
const YES = also(set('evet', 'tamam', 'tamamdır', 'olur', 'onayla', 'onaylıyorum', 'izin ver', 'devam', 'devam et', 'yap', 'yes', 'ok', 'okay', 'allow', 'sure', 'go on', 'continue'), 'yes');
const NO = also(set('hayır', 'iptal', 'vazgeç', 'reddet', 'izin verme', 'yapma', 'no', 'deny', 'cancel'), 'no');
const STOP = also(set('dur', 'durdur', 'dur dur', 'stop', 'iptal', 'vazgeç', 'bekle', 'kes', 'yeter', 'tamam dur'), 'stop');
const STOP_LISTENING = also(set('dinlemeyi kapat', 'dinlemeyi durdur', 'dinlemeyi bırak', 'mikrofonu kapat', 'sus', 'stop listening', 'mic off',
  'kendini kapat', 'kapan', 'uyu', 'uyku moduna geç', 'beni dinleme', 'dinleme', 'sağır ol', 'kulaklarını kapat', 'go to sleep', 'stop listening to me'), 'deaf');
/** "tamam kendini kapat artık": the phrase anywhere in a short sentence (v1.0 deaf mode). */
const DEAF_PHRASES = ['kendini kapat', 'beni dinleme', 'dinlemeyi kapat', 'dinlemeyi bırak', 'mikrofonu kapat', 'uyku moduna geç', 'kulaklarını kapat', 'stop listening'];
/** v1.1: "kanka hadi dur", "tamam bu kadar" — a stop anywhere in a short sentence. */
const STOP_WORDS = new Set(['dur', 'durdur', 'yeter', 'iptal', 'vazgeç', 'stop', 'kes']);
const STOP_PHRASES = ['bu kadar', 'dur artık', 'yeter artık', 'iptal et'];
/** v1.4: a stop anywhere in a longer sentence, too ("tam bunu boş ver dur bir dakika dur dur") —
 *  1.3 took those for new tasks and started over. Not when a new instruction follows it ("boş ver,
 *  Discord'u aç"), nor when something else is to be stopped ("videoyu durdur", "siparişi iptal et"). */
const STOP_LONG = ['boş ver', 'boşver', 'dur dur', 'durur musun', 'dur bir dakika', 'bir dakika dur', 'bir saniye dur', 'dur bir saniye', 'dur artık', 'bırak onu', 'bırak artık', 'yeter artık', 'iptal et', 'vazgeçtim', 'tamam dur', 'stop it'];
const TO_SELF = new Set(['bunu', 'onu', 'şunu', 'hepsini', 'işlemi', 'görevi', 'kendini', 'tamam', 'yok', 'hayır', 'dur', 'artık', 'şimdi', 'yeter', 'hemen', 'lütfen', 'kanka', 'reis', 'abi', 'ya', 'be', 'hadi',
  'tam', 'bi', 'bir', 'dakika', 'saniye', 'neyse', 've', 'sen', 'lan', 'oğlum', 'boş', 'ver', 'please', 'just', 'ok']);
export function wantsStop(n: string): boolean {
  const w = n.split(' ');
  // another language: its word for it in a short sentence
  if (own.stop.some(s => n === s || (w.length <= 5 && ` ${n} `.includes(` ${s} `)))) return true;
  if (w.length > 14) return false;
  let at = -1; // the last word of the last stop
  w.forEach((x, i) => {
    if (!STOP_WORDS.has(x)) return;
    // "videoyu durdur", "üyeliğimi iptal et": something with a name is meant
    if (i > 0 && x !== 'dur' && x !== 'yeter' && !TO_SELF.has(w[i - 1])) return;
    if (w.length <= 5 || w[i + 1] === undefined || x === 'dur') at = i;
  });
  for (const p of [...STOP_PHRASES, ...STOP_LONG]) {
    const k = ` ${n} `.lastIndexOf(` ${p} `);
    if (k < 0) continue;
    const first = n.slice(0, k).split(' ').filter(Boolean).length;
    if (p === 'iptal et' && first > 0 && !TO_SELF.has(w[first - 1])) continue;
    at = Math.max(at, first + p.split(' ').length - 1);
  }
  if (at < 0) return false;
  // what comes after it is no instruction
  return !w.slice(at + 1).some(x => VERBS.has(x) && !TO_SELF.has(x) && !STOP_WORDS.has(x) && x !== 'bekle' && x !== 'et');
}
/** "hadi", "kanka hızlı ol": a push, not a new task — while working it changes nothing (a restart
 *  would only make it slower). */
const PUSH = new Set(['hadi', 'haydi', 'hadisene', 'kanka', 'reis', 'abi', 'ya', 'be', 'hızlı', 'hızlıca', 'çabuk', 'acele', 'et',
  'ol', 'olsun', 'olsana', 'olur', 'musun', 'lan', 'oğlum', 'hızlan', 'çabucak', 've', 'artık', 'lütfen', 'bekliyorum', 'devam', 'biraz', 'daha', 'yap', 'tamam',
  // v1.4: "hadi bakalım", "çok bekledim be kanka hızlı ol", "ne oldu", "yavaşsın"
  'bakalım', 'bekledim', 'bekletme', 'çok', 'ne', 'oldu', 'yavaş', 'yavaşsın', 'niye', 'neden', 'kankam', 'dostum', 'kral', 'e', 'uyuma', 'naptın', 'bitti', 'mi', 'bitmedi', 'hala', 'hâlâ', 'bir', 'bi', 'şunu', 'bunu', 'öyle', 'ederim', 'et']);
const CALLS = new Set(['kanka', 'reis', 'abi', 'ya', 'be', 'lan', 'oğlum', 'tamam', 'olur', 'kankam', 'dostum', 'kral', 'lütfen', 'artık']);
const PUSH_CORE = new Set(['hadi', 'haydi', 'hadisene', 'hızlı', 'hızlıca', 'çabuk', 'acele', 'hızlan', 'çabucak', 'bekliyorum', 'bekledim', 'bekletme', 'devam', 'yavaş', 'yavaşsın', 'uyuma', 'bitti', 'bitmedi']);
export function isPush(n: string): boolean {
  const w = n.split(' ').filter(Boolean);
  if (w.length === 0 || w.length > 8 || !w.every(x => PUSH.has(x))) return false;
  return w.some(x => PUSH_CORE.has(x)) || /^ne oldu( kanka| reis| abi)?$/.test(n) || w.every(x => CALLS.has(x));
}
/** v1.3: "tamam teşekkür ederim", "eyvallah kanka", "süper oldu": kind words, no task — 1.2 stopped
 *  the running task for them and started an agent that said "rica ederim". */
const THANKS = new Set(['teşekkür', 'teşekkürler', 'sağol', 'sağ', 'eyvallah', 'eyv', 'süper', 'harika', 'mükemmel', 'aferin', 'helal', 'bravo', 'thanks', 'thank']);
const THANKS_WITH = new Set([...THANKS, 'ederim', 'ederiz', 'ol', 'olsun', 'çok', 'sana', 'oldu', 'tamam', 'tamamdır', 'kanka', 'reis', 'abi', 'güzel', 'iyi', 'işte', 'bu', 'be', 'ya',
  'şimdi', 'peki', 'evet', 'valla', 'you', 'canım', 'dostum', 'kral', 'kardeşim']);
export function isThanks(n: string): boolean {
  const w = n.split(' ').filter(Boolean);
  return w.length > 0 && w.length <= 6 && w.some(x => THANKS.has(x)) && w.every(x => THANKS_WITH.has(x));
}
/** v1.6: words on the way to a sentence ("Tamam şimdi", "Tamam nedir"): the agent was started for
 *  them and asked what it should do. */
const NOISE = new Set(['tamam', 'tamamdır', 'şimdi', 'evet', 'hayır', 'peki', 'şey', 'nedir', 'yani', 'işte', 'hani', 'e', 'ee', 'eee', 'hmm', 'hım', 'hı', 'ya', 'mı', 'mi', 'be', 'kanka', 'reis', 'abi', 'bir', 'bi', 'o', 'bu', 'şu',
  'de', 'da', 've', 'sonra', 'neyse', 'ha', 'aha', 'aynen', 'öyle', 'böyle', 'bakalım', 'bak', 'dostum', 'lan', 'ok', 'okay', 'so', 'well', 'now']);
export function isNoise(n: string): boolean {
  const w = n.split(' ').filter(Boolean);
  return w.length > 0 && w.length <= 5 && w.every(x => NOISE.has(x));
}

/** v1.9: does it ask for anything? A verb that orders, a question, a wish. Without one the agent is
 *  not started on it while it is still being said ("tam", "öyle işte", "bana 19"). */
const ASKING = /(?:^| )(?:kaç\p{L}*|ne|nedir|neler|nerede|nerde|neden|niye|niçin|kim|kimin|kime|hangi\p{L}*|nasıl|m[ıiuü]|m[ıiuü]s[ıiuü]n\p{L}*|m[ıiuü]y[ıiuü]\p{L}*|istiyorum|isterim|isterdim|lazım|gerek|gerekiyor|olsun|lütfen|open|close|write|type|click|press|search|find|show|play|go|stop|start|delete|send|read|tell|make|take|turn|what|who|why|how|when|where|please)(?= |$)/u;
const ORDERING = /\p{L}{2,}(?:sana|sene|[ae]l[ıi]m|ıver|iver|uver|üver|ıp|ip|up|üp|[ıiuü]n[ıiuü]z)$/u;
export function asksFor(n: string): boolean {
  if (!isTurkish()) return n.split(' ').length >= 3 || /\p{Script=Han}|\p{Script=Hiragana}|\p{Script=Thai}/u.test(n);
  if (ASKING.test(n)) return true;
  if (/^(biraz |biraz daha |daha )?(aşağı|yukarı|geri|ileri|enter|tam ekran|sonraki|önceki)( sekme| şarkı| video)?$/.test(n)) return true;
  return n.split(' ').some(w => (VERBS.has(w) && w !== 'ol') || (ORDERING.test(w) && !NOT_IP.has(w)));
}
/** v1.9: talk with somebody in the room ("ama sonuçta yani uzak yani bence", "dün hiç uyumadım
 *  yemin ederim kanka"): a longer sentence that asks for nothing and tells something. */
const TELLING = new Set(['yani', 'lan', 'oğlum', 'yemin', 'valla', 'vallahi', 'ama', 'çünkü', 'sonuçta', 'bence', 'galiba', 'herhalde', 'zaten', 'keşke', 'amk', 'aynen', 'dün', 'halbuki', 'meğer', 'demek', 'var', 'yok', 'değil']);
export function isTalk(n: string): boolean {
  if (!isTurkish()) return false;
  const w = n.split(' ').filter(Boolean);
  if (w.length < 5 || asksFor(n)) return false;
  return w.some(x => TELLING.has(x) || /\p{L}{2,}(?:[dt][ıiuü](?:m|n|k|lar|ler)?|m[ıiuü]ş(?:[ıiuü]m|s[ıiuü]n|lar|ler)?|[ıiuü]yor(?:um|sun|uz|lar|du)?)$/u.test(x));
}

/** v1.6: what of `text` has not been acted on yet, when `used` (normalised words) was done before
 *  the recognizer had finished with the sentence. `left`: what of `used` is still to come. */
export function unused(text: string, used: string): { rest: string; left: string } {
  const raw = text.split(/\s+/).filter(Boolean);
  const u = used.split(' ').filter(Boolean);
  if (!u.length) return { rest: text, left: '' };
  // word by word (an apostrophe makes two words of one: "Discord'u")
  let i = 0, k = 0;
  while (i < raw.length && k < u.length) {
    const w = normSpeech(raw[i]).split(' ').filter(Boolean);
    if (!w.every((x, j) => u[k + j] === x || k + j >= u.length)) break;
    k += w.length;
    i++;
  }
  if (k >= u.length) return { rest: raw.slice(i).join(' '), left: '' };
  if (i >= raw.length) return { rest: '', left: u.slice(k).join(' ') };
  // written a little differently in the end ("operayı aç" → "Opera'yı aç"): the same words
  const a = normSpeech(text).replace(/ /g, ''), b = used.replace(/ /g, '');
  if (Math.abs(a.length - b.length) <= 3 && distance(a, b) <= Math.max(2, Math.floor(b.length / 6))) return { rest: '', left: '' };
  return { rest: text, left: '' };
}
function distance(a: string, b: string): number {
  let row = Array.from({ length: b.length + 1 }, (_, j) => j);
  for (let i = 1; i <= a.length; i++) {
    const next = [i];
    for (let j = 1; j <= b.length; j++) next[j] = Math.min(row[j] + 1, next[j - 1] + 1, row[j - 1] + (a[i - 1] === b[j - 1] ? 0 : 1));
    row = next;
  }
  return row[b.length];
}

/** v1.7: "sesli cevabı kapat", "cevapları sesli söyle": spoken answers off / on. */
export function speakWish(n: string): 'on' | 'off' | null {
  const t = n.split(' ').filter(w => !['tamam', 'artık', 'lütfen', 'kanka', 'reis', 'abi', 'bana', 'şu', 'bi', 'bir', 'daha', 'please'].includes(w)).join(' ');
  if (/^(sesli (cevab[ıi]|cevapları|cevap vermeyi|konuşmayı) (kapat|bırak|kes)|sesli (cevap verme|konuşma)|cevapları sesli (söyleme|okuma|verme)|stop speaking answers)$/.test(t)) return 'off';
  if (/^(sesli (cevab[ıi]|cevapları) (aç|başlat)|sesli (cevap ver|konuş)|cevapları sesli (söyle|oku|ver)|speak your answers)$/.test(t)) return 'on';
  return null;
}
/** While phase speaks: only its voice is meant, not the microphone or the task. */
const HUSH = also(set('sus', 'sus artık', 'tamam sus', 'sessiz ol', 'sessiz', 'konuşma', 'dur', 'dur artık', 'tamam dur', 'yeter', 'tamam yeter', 'kes', 'kes sesini', 'tamam', 'tamamdır', 'anladım', 'tamam anladım', 'okuma', 'be quiet', 'quiet', 'stop', 'shut up', 'okay', 'ok'), 'hush');
/** Will this be answered in words? (the natural voice gets ready meanwhile) */
const asks = (t: string) => /\?\s*$/.test(t) || /(^| )(kaç|kaçı|ne|nedir|neler|nerede|nerde|neden|niye|kim|kimin|hangi|hangisi|nasıl|anlat|özetle|özet|söyle|oku|açıkla|mı|mi|mu|mü|what|who|why|how|when|tell|read|explain|summarize)( |$)/.test(normSpeech(t));

/** Other languages: a sentence that ends in one of these goes on. */
const WAITING = new Set(('and or but then the a an to of in on at for with from my this that is und oder dann der die das ein eine zu mit von für et ou puis le la les un une de du des à avec pour '
  + 'y o luego el los las en con para por e poi il lo gli di da a em com и или а в на с к для i oraz w z na do het een van en dan').split(' '));
/** Does a spoken sentence sound finished? Turkish puts the verb last: "…bilim kurgu filmi" (an
 *  object waiting for its verb) or "…ve" wait a moment for the rest; "…aç", "…açar mısın" don't. */
const CONNECTORS = new Set(['ve', 'ile', 'sonra', 'bir', 'bi', 'bana', 'şu', 'bu', 'o', 'da', 'de', 'ama', 'için', 'gibi', 'kadar', 'daha',
  'çok', 'en', 'ya', 'yani', 'hem', 'ayrıca', 'ardından', 'oradan', 'ordan', 'buradan', 'sonrasında', 'mesela', 'tane', 'şey', 'kanka', 'reis', 'abi']);
const VERBS = new Set(['aç', 'kapat', 'kapa', 'yaz', 'gir', 'git', 'gel', 'geç', 'tıkla', 'bas', 'söyle', 'göster', 'ara', 'bul', 'sil', 'yap', 'et',
  'oynat', 'çal', 'gönder', 'at', 'oku', 'anlat', 'kaydır', 'in', 'çık', 'seç', 'indir', 'yükle', 'değiştir', 'ekle', 'kopyala', 'yapıştır',
  'durdur', 'başlat', 'bak', 'al', 'ver', 'getir', 'koy', 'dön', 'izle', 'dinle', 'bekle', 'kaldır', 'sor', 'cevapla', 'hesapla', 'çevir',
  'yenile', 'kilitle', 'duraklat', 'yakınlaştır', 'uzaklaştır', 'yaklaştır', 'hatırlat', 'uyar', 'arat', 'sar', 'yasla', 'kur', 'ayarla', 'büyüt', 'küçült', 'temizle', 'hazırla', 'başla', 'oyna', 'yolla', 'kaydet', 'aktar', 'paylaş', 'beğen', 'takip', 'kapatır', 'dur', 'ol',
  'taşı', 'sürükle', 'işaretle', 'doldur', 'çalıştır', 'güncelle', 'listele', 'özetle', 'sırala', 'boşalt', 'düzenle', 'oluştur', 'yanıtla']);
export function soundsFinished(text: string): boolean {
  if (/[?.!。？！؟]\s*$/.test(text)) return true;
  if (!isTurkish()) return !WAITING.has(normSpeech(text).split(' ').pop() || '');
  if (/['’](y?[aeıiuü]|[dt][ae]n?|n[ıiuü]n?)\s*$/i.test(text)) return false; // "Volkan'a …"
  const n = normSpeech(text);
  const last = n.split(' ').pop() || '';
  if (!last) return true;
  if (CONNECTORS.has(last)) return false;
  if (VERBS.has(last)) return true;
  // whole commands without a verb (v1.4)
  if (/^(biraz |biraz daha |daha )?(aşağı|yukarı|geri|ileri|enter|tam ekran|sonraki|önceki)( sekme| şarkı)?$/.test(n) || /(kaç|kaçı|ne)$/.test(n)) return true;
  if (/^m[ıiuü]$/.test(last)) return true; // the question particle ("açtın mı")
  if (/(m[ıiuü]s[ıiuü]n|m[ıiuü]s[ıiuü]n[ıi]z|sana|sene|s[ıi]n|l[ıi]m|lütfen|tamam|teşekkürler|sağol)$/.test(last)) return true;
  // a word in a case ending (accusative / dative / locative / ablative) waits for its verb
  if (/(dan|den|tan|ten|da|de|ta|te|ya|ye|yı|yi|yu|yü|nı|ni|nu|nü|na|ne)$/.test(last)) return false;
  if (/[ıiuüae]$/.test(last) && last.length > 3) return false;
  return true;
}

/** v1.2: "tamamen kapan": phase quits (the bar, the engine, everything). */
const QUIT_PHRASES = ['tamamen kapan', 'kendini tamamen kapat', 'tamamen kapat kendini', 'programdan çık', 'uygulamadan çık', 'phaseden çık', 'feyzden çık'];
export function wantsQuit(n: string): boolean {
  return n.split(' ').length <= 6 && QUIT_PHRASES.some(p => n.includes(p));
}

/** v1.5: "tamam kendini de kapatabilirsin görüşürüz", "tamam mı kendini kapat kapat defol git":
 *  the longer ways to say it went to the agent, which answered that it could not. */
const DEAF_SELF = /(?:^| )kendini(?: de| da| bi| bir| artık| hemen| şimdi| lütfen)? (?:kapa|(?:kapat|kapan|sustur)(?!ma(?:d|$| ))\p{L}*)(?= |$)/u;
const DEAF_LISTEN = /(?:^| )(?:beni (?:artık )?dinleme|dinlemeyi (?:artık )?(?:kapat|bırak|kes|durdur)\p{L}*|mikrofonu(?:nu)? (?:da |de )?kapat\p{L}*|ses(?:li)? komut\p{L}* kapat\p{L}*|kulaklarını kapat\p{L}*|uyku moduna geç\p{L}*|stop listening|go to sleep)(?= |$)/u;
const BYE = /(?:^| )(?:görüşürüz|görüşmek üzere|güle güle|hoşça ?kal|hoşçakal|defol(?: git)?|iyi geceler|bay ?bay|bye(?: bye)?|goodbye|good night)(?= |$)/u;
/** Words a goodbye may come with; anything else is an instruction ("Ayşe'ye iyi geceler yaz"). */
const BYE_WITH = new Set(['tamam', 'tamamdır', 'mı', 'hadi', 'haydi', 'kanka', 'reis', 'abi', 'dostum', 'kral', 'kardeşim', 'canım', 'o', 'zaman', 'şimdilik', 'bu', 'kadar', 'yeter', 'ok', 'okay', 'peki',
  'sana', 'sağol', 'sağ', 'ol', 'teşekkürler', 'teşekkür', 'ederim', 'eyvallah', 'sonra', 'yarın', 'ben', 'gidiyorum', 'yatıyorum', 'kaçtım', 'be', 'ya', 'lan', 'artık', 'thanks', 'phase', 'feyz', 'git', 'işim', 'bitti']);
/** Verbs that belong to the goodbye itself or say nothing on their own. */
const NO_WORK = new Set(['git', 'ol', 'gel', 'bırak', 'et', 'bekle', 'dur', 'yap', 'olur', 'tamam']);
const NOT_IP = new Set(['sahip', 'garip', 'takip', 'kulüp', 'grup', 'kayıp', 'rakip', 'galip', 'tertip']);
/** v1.8: "bunu aşağı al, videoyu açıp f11 yap, sonra kendini kapat": the work that comes before it.
 *  1.7 only heard the "kendini kapat", closed at once and did none of it. '' = nothing to do first. */
export function beforeDeaf(text: string): string {
  const n = normSpeech(text);
  const m = DEAF_SELF.exec(n) || DEAF_LISTEN.exec(n);
  if (!m) return '';
  const raw = text.split(/\s+/).filter(Boolean);
  const upto = n.slice(0, m.index).split(' ').filter(Boolean).length;
  let i = 0, k = 0;
  while (i < raw.length && k < upto) { k += normSpeech(raw[i]).split(' ').filter(Boolean).length; i++; }
  // "… aç, sonra da kendini kapat": the link goes with it
  while (i > 0 && ['ve', 'sonra', 'sonrasında', 'ondan', 'ardından', 'da', 'de', 'en', 'son', 'bir', 'artık', 'tamam', 'then', 'and'].includes(normSpeech(raw[i - 1]))) i--;
  const t = raw.slice(0, i).join(' ').replace(/[,;.\s]+$/, '');
  const b = normSpeech(t), w = b.split(' ').filter(Boolean);
  if (w.length < 2 || w.length > 60 || DEAF_LISTEN.test(b)) return '';
  // "kapat" alone is meant for phase, "YouTube'u kapat" is not
  const own = (x: string, i: number) => (x === 'kapat' || x === 'kapa') && (i === 0 || TO_SELF.has(w[i - 1]) || FILLERS.has(w[i - 1]) || w[i - 1] === 'mı');
  return w.some((x, i) => (VERBS.has(x) && !NO_WORK.has(x) && !own(x, i)) || (/\p{L}{2,}(?:ıp|ip|up|üp)$/u.test(x) && !NOT_IP.has(x))) ? t : '';
}
/** … said while it works: "bitince kendini kapat", "sonra da kendini kapat". */
export function deafLater(n: string): boolean {
  const m = DEAF_SELF.exec(n);
  return !!m && /(?:^| )(?:bitince|bittiğinde|bitirince|bitirdiğinde|bitirip|bitir|bittikten|bitirdikten|sonra|sonrasında|ardından)(?= |$)/.test(n.slice(0, m.index));
}
export function wantsDeaf(n: string): boolean {
  const w = n.split(' ');
  if (w.length <= 3 && STOP_LISTENING.has(n)) return true;
  if (w.length <= 6 && DEAF_PHRASES.some(p => ` ${n} `.includes(` ${p} `))) return true;
  if (w.length > 24) return false;
  const m = DEAF_SELF.exec(n) || DEAF_LISTEN.exec(n);
  if (m) {
    // "… 10 dakika sonra bilgisayarı kapat" after it is another matter: only phase itself is meant
    // when no new instruction with a verb of its own follows
    const rest = n.slice(m.index + m[0].length).trim().split(' ').filter(Boolean);
    return !rest.some(x => VERBS.has(x) && !['kapat', 'kapa', 'git', 'ol', 'gel'].includes(x));
  }
  const b = BYE.exec(n);
  if (!b || w.length > 9) return false;
  return `${n.slice(0, b.index)} ${n.slice(b.index + b[0].length)}`.split(' ').filter(Boolean).every(x => BYE_WITH.has(x));
}

/** v1.5: a longer instruction ("… aç, … yaz ve …"): people take breath in the middle of it. */
export function hasParts(text: string): boolean {
  const w = normSpeech(text).split(' ');
  const verbs = w.filter((x, i) => (VERBS.has(x) || /(ıp|ip|up|üp|dıktan|dikten|duktan|dükten|tıktan|tikten)$/.test(x)) && x !== w[i - 1]).length;
  return verbs >= 2 || (verbs >= 1 && w.length >= 9);
}
/** "yok öyle değil", "hayır …", "aslında …": what follows replaces what was said, it does not go on. */
const CORRECTS = /^(?:yok|hayır|öyle değil|onu değil|yanlış|aslında|dur|bekle|vazgeç|iptal|boş ver|yerine|no|wait|actually)(?= |$)/;
export function corrects(n: string): boolean { return CORRECTS.test(n) || /(?:^| )(?:onun yerine|yanlış oldu|öyle değil|geri al)(?= |$)/.test(n); }

/** Called by its name: one short, quiet note (v1.5). */
function blip(): void {
  try {
    const ctx = new AudioContext();
    const o = ctx.createOscillator(), g = ctx.createGain(), at = ctx.currentTime + 0.01;
    o.type = 'sine';
    o.frequency.setValueAtTime(620, at);
    o.frequency.exponentialRampToValueAtTime(930, at + 0.09);
    g.gain.setValueAtTime(0, at);
    g.gain.linearRampToValueAtTime(0.07, at + 0.015);
    g.gain.exponentialRampToValueAtTime(0.0006, at + 0.2);
    o.connect(g).connect(ctx.destination);
    o.start(at);
    o.stop(at + 0.22);
    o.onended = () => void ctx.close();
  } catch { /* no sound */ }
}

/** Two soft notes for a reminder. */
function chime(): void {
  try {
    const ctx = new AudioContext();
    [[660, 0], [880, 0.17], [660, 0.9], [880, 1.07]].forEach(([f, t]) => {
      const o = ctx.createOscillator(), g = ctx.createGain(), at = ctx.currentTime + 0.05 + t;
      o.type = 'sine';
      o.frequency.value = f;
      g.gain.setValueAtTime(0, at);
      g.gain.linearRampToValueAtTime(0.16, at + 0.02);
      g.gain.exponentialRampToValueAtTime(0.0008, at + 0.7);
      o.connect(g).connect(ctx.destination);
      o.start(at);
      o.stop(at + 0.75);
    });
    setTimeout(() => void ctx.close(), 2600);
  } catch { /* no sound device */ }
}

class Store {
  // connection + engine
  conn = $state<Conn>(TEST ? 'online' : 'connecting');
  lang = $state<Lang>((store('lang') as Lang) || (navigator.language?.startsWith('tr') ? 'tr' : 'en'));
  version = $state('');
  /** "windows" | "linux" | "macos" */
  os = 'windows';
  /** "1" for 1.0.0, "1.1" for 1.1.0 */
  get versionShown(): string { return (this.version || '1').replace(/(?:\.0)+$/, ''); }
  settings = $state<Record<string, any>>({});
  connectors = $state<Connector[]>([]);
  connector = $state('');
  clients = $state<any[]>([]);
  hotkey = $state('');
  pttKey = $state('');

  // run
  run = $state<Run>('idle');
  external = $state(false);
  title = $state('');
  steps = $state<Step[]>([]);
  agentText = $state('');
  thumb = $state('');
  thumbWin = $state('');
  pt = $state<[number, number] | null>(null);
  startedAt = $state(0);
  confirm = $state<Confirm | null>(null);
  skills = $state<{ folder: string; list: { name: string; title: string; title_tr: string; own: boolean; when: string[] }[] }>({ folder: '', list: [] });
  brain = $state<{ folder: string; own: boolean; missing: boolean; notes: number; memory: number; always: number; vaults: { name: string; path: string }[] } | null>(null);
  ask = $state<{ question: string; options: string[] } | null>(null);
  result = $state<Result | null>(null);

  // ui
  draft = $state('');
  menu = $state<Menu>(null);
  /** the user is dragging the bar */
  held = $state(false);
  panel = $state(false);
  toasts = $state<Toast[]>([]);
  connect = $state<'hidden' | 'offer' | 'busy' | 'ok' | 'fail'>('hidden');
  // settings window (v0.6.6): agent cards with models, usage and one-click setup
  settingsTab = $state<SettingsTab>('agent');
  models = $state<Record<string, ModelsInfo>>({});
  usage = $state<Record<string, UsageInfo>>({});
  setup = $state<Record<string, SetupInfo>>({});
  tests = $state<Record<string, TestInfo>>({});
  storage = $state<Storage | null>(null);
  cleaning = $state(false);
  private agentTimers: Record<string, number> = {};
  connectMsg = $state('');
  settle = $state(0); // bumped on success → logo "aligned slashes"
  shake = $state(0); // bumped on error

  // voice
  voice = $state<VoiceInfo>({ state: 'unknown' });
  voiceCard = $state(false);
  mic = $state<Mic>('off');
  level = $state(0);
  micHint = $state('');
  // hands-free: tap the mic → the bar folds into the logo and listens; every pause after speech
  // runs what was said (no text box in between)
  handsFree = $state(false);
  hearing = $state(false); // someone is talking right now
  thinking = $state(false); // an utterance is being transcribed
  ack = $state(0); // bumped when a spoken command is taken
  private hf: Recorder | null = null;
  private hfSeg: Segmenter | null = null;
  // browser speech recognition (Google's, through phase's invisible Chrome window — see stt.rs):
  // results stream while you talk; whisper is the fallback
  sttMode = $state<'browser' | 'whisper' | null>(null);
  private sttOk: boolean | null = null; // null = not tried yet this session
  private sttLive = false;
  private sttTimer = 0;
  private sttMerge = 0;
  private sttBuf: string[] = [];
  private sttNetErrors = 0;
  /** when the sentence being spoken began (ms) */
  private speechAt = 0;
  /** the last spoken task and when it was started: more of the same breath joins it (v1.5) */
  private lastSpoken: { text: string; at: number } | null = null;
  // "Hey …" (v1.5): while phase does not listen, the recognizer runs only to hear its name
  hidden = $state(false); // the bar's window is hidden
  standby = $state(false); // listening for the name, nothing else
  wakeTrouble = $state(false); // the recognizer cannot be used for it right now
  teaching = $state<null | 'listen' | 'heard' | 'missed'>(null); // settings: "say it once"
  taughtAs = $state('');
  private teachTimer = 0;
  private wakeCut = false; // the sentence that woke phase still has the name in it
  private wokenHidden = false;
  private wokeAt = 0; // this listening began with "hey …": it ends by itself sooner
  shot = $state<Shot | null>(null); // the last screenshot (its preview card)
  private shotTimer = 0;
  private pttStt = false;
  private pttFinals: string[] = [];
  private pttPartial = '';
  private pttEnded: (() => void) | null = null;
  private hfQueue: Blob[] = [];
  private hfBusy = false;
  private hfLastSpeech = 0;
  private hfTimer = 0;
  private pendingTitle = '';
  private lastWarm = -1e9;
  private rec = new Recorder();
  private micDownAt = 0;
  private micSource: 'button' | 'hotkey' = 'button';
  private tapMode = false;
  private autoSubmit = false;
  private maxTimer = 0;
  private warmTimer = 0;

  private ws: WebSocket | null = null;
  private retry = 0;
  private toastId = 0;
  private resultTimer = 0;
  sent: Ev[] = [];

  // ── derived ──
  currentConnector = $derived(this.connectors.find(c => c.id === this.connector) ?? null);
  busy = $derived(this.run === 'running' || this.run === 'paused');
  logo = $derived<LogoMode>(
    this.handsFree
      ? (this.thinking ? 'think' : this.hearing ? 'meter' : this.run === 'running' ? 'work' : 'meter')
      : this.mic === 'listening' ? 'meter'
        : this.mic === 'transcribing' || this.mic === 'arming' ? 'think'
          : this.run === 'running' ? 'work'
            : 'idle',
  );
  dot = $derived(
    this.conn !== 'online' ? 'off'
      : this.confirm || this.ask ? 'warn'
        : this.run === 'error' ? 'error'
          : this.busy ? 'work'
            : this.currentConnector?.available === false ? 'warn'
              : 'ok',
  );
  progress = $derived(this.run === 'done' ? 1 : this.busy ? 0.12 + 0.8 * (1 - Math.exp(-this.steps.length / 6)) : 0);

  /** "Hey …" is on and phase does nothing else with the microphone right now. */
  wakeWanted = $derived(this.settings['voice.wake'] === true && this.settings['voice.engine'] !== 'whisper' && this.conn === 'online'
    && !this.handsFree && this.mic === 'off' && this.teaching !== 'listen' && !this.wakeTrouble);

  tr = (k: Key, vars?: Record<string, string | number>) => t(this.lang, k, vars);

  // ───────────────────────── transitions ─────────────────────────

  private goRun(to: Run): void {
    if (to === this.run) return;
    if (!RUN_NEXT[this.run].includes(to)) {
      // an event arrived out of order (e.g. run_end after a reconnect): accept but log
      console.debug(`run: ${this.run} → ${to} (forced)`);
    }
    this.run = to;
  }

  private goMic(to: Mic): boolean {
    if (to === this.mic) return true;
    if (!MIC_NEXT[this.mic].includes(to)) return false;
    this.mic = to;
    return true;
  }

  // ───────────────────────── engine connection ─────────────────────────

  send(o: Ev): void {
    this.sent.push(o);
    if (this.sent.length > 200) this.sent.shift();
    if (TEST) return;
    if (this.ws && this.ws.readyState === 1) this.ws.send(JSON.stringify(o));
  }

  connectWs(): void {
    if (TEST) return;
    const proto = location.protocol === 'https:' ? 'wss' : 'ws';
    let ws: WebSocket;
    try {
      ws = new WebSocket(`${proto}://${location.host}/ws?t=${encodeURIComponent(TOKEN)}`);
    } catch {
      this.reconnect();
      return;
    }
    this.ws = ws;
    ws.onopen = () => {
      this.retry = 0;
      this.conn = 'online';
      this.send({ type: 'voice_status' });
    };
    ws.onmessage = e => {
      let ev: Ev;
      try { ev = JSON.parse(e.data); } catch { return; }
      try { this.handle(ev); } catch (err) { console.error(err); }
    };
    ws.onclose = () => {
      if (this.ws !== ws) return;
      this.conn = this.retry > 3 ? 'offline' : 'connecting';
      this.reconnect();
    };
  }

  private reconnect(): void {
    const d = Math.min(8000, 350 * Math.pow(1.7, this.retry++)) * (0.85 + Math.random() * 0.3);
    setTimeout(() => this.connectWs(), d);
  }

  // ───────────────────────── engine → UI ─────────────────────────

  handle(ev: Ev): void {
    switch (ev.type) {
      case 'hello': return this.onHello(ev);
      case 'status':
        if (ev.state === 'paused') { this.goRun('paused'); this.title = this.tr('paused'); }
        else if (ev.state === 'running' && this.run === 'paused') { this.goRun('running'); this.title = this.tr('working'); }
        return;
      case 'paused': this.goRun('paused'); this.title = this.tr('paused'); return;
      case 'run_start': return this.onRunStart(ev);
      case 'action': return this.onAction(ev);
      case 'result': return this.onResult(ev);
      case 'thought':
        if (ev.text) this.title = String(ev.text).split('\n')[0].slice(0, 120);
        return;
      case 'agent_text':
        if (ev.delta) this.agentText += ev.text || '';
        else this.agentText = ev.text || '';
        if (this.agentText.length > 4000) this.agentText = this.agentText.slice(-4000);
        return;
      case 'info': return this.onInfo(ev);
      case 'observation':
        if (ev.thumb) this.thumb = String(ev.thumb).startsWith('data:') ? ev.thumb : 'data:image/jpeg;base64,' + ev.thumb;
        if (ev.window) this.thumbWin = ev.window;
        return;
      case 'safety':
        this.toast(`${ev.action || ''} — ${ev.reason || ''}`, 'warn');
        return;
      case 'confirm_request':
        this.confirm = { id: ev.id, label: ev.label || '', reason: ev.reason || '' };
        this.menu = null;
        return;
      case 'confirm_result':
        if (this.confirm?.id === ev.id) this.confirm = null;
        return;
      case 'answer':
        // the engine lets the words run over the screen; phase says them (`say`: exactly those)
        if (ev.text) this.speak(String(ev.text), ev.say ? String(ev.say) : '');
        return;
      case 'tts': return this.onTts(ev);
      case 'ask':
        if (ev.question || ev.text) this.speak(String(ev.question || ev.text), ev.say ? String(ev.say) : '');
        this.ask = { question: ev.question || ev.text || '', options: Array.isArray(ev.options) ? ev.options.map(String).slice(0, 5) : [] };
        this.liveStep('ask', this.ask.question);
        if (this.settings['ui.live'] !== false) this.panel = false;
        return;
      case 'ask_end':
        this.ask = null;
        return;
      case 'skills': this.skills = { folder: String(ev.folder || ''), list: Array.isArray(ev.skills) ? ev.skills : [] }; return;
      case 'brain': this.brain = { folder: String(ev.folder || ''), own: ev.own !== false, missing: !!ev.missing, notes: +(ev.notes || 0), memory: +(ev.memory || 0), always: +(ev.always || 0), vaults: Array.isArray(ev.vaults) ? ev.vaults : [] }; return;
      case 'dock': host.call('dock', { place: String(ev.place || '') }); return;
      // v1.5: the agent was told "kendini kapat" (its task ends by itself)
      case 'rest': void this.goDeaf(false); return;
      case 'shot':
        this.shot = { ...(ev as unknown as Shot), thumb: 'data:image/jpeg;base64,' + ev.thumb };
        this.keepShot(false);
        return;
      case 'reminder':
        chime(); // (the words are on the screen and are read aloud)
        if (this.settings['agent.answers'] === false) this.toast(`${ev.title || ''}: ${ev.text || ''}`, 'info');
        return;
      case 'live': return this.onLive(ev);
      case 'storage':
        this.storage = { conversations: Number(ev.conversations) || 0, bytes: Number(ev.bytes) || 0, removed: ev.removed };
        this.cleaning = false;
        return;
      case 'run_end': return this.onRunEnd(ev);
      case 'run_superseded': return; // a new instruction replaced it; its run_start follows
      case 'error':
        if (!this.busy) this.toast(codeText(this.lang, ev.code, ev.message || ''), 'error');
        return;
      case 'connector_status':
        return;
      case 'connect_result': return this.onConnectResult(ev);
      case 'voice_state': return this.onVoiceState(ev);
      case 'stt': return this.onStt(ev);
      case 'early_plan': return this.onPlan(ev);
      case 'models': return this.onModels(ev);
      case 'usage': return this.onUsage(ev);
      case 'connector_setup': return this.onSetup(ev);
      case 'connector_test': {
        const id = String(ev.connector || '');
        if (!id) return;
        const checks: TestCheck[] = (Array.isArray(ev.checks) ? ev.checks : []).map((c: Ev) => ({
          id: String(c.id || ''), ok: c.ok === true ? true : c.ok === false ? false : null, detail: String(c.detail || ''),
        }));
        this.tests = { ...this.tests, [id]: { checks, done: !!ev.done } };
        return;
      }
    }
  }

  private onHello(h: Ev): void {
    this.version = h.version || this.version;
    this.os = String(h.os || 'windows');
    setSystem(this.os);
    this.settings = { ...(h.settings || {}) };
    this.connectors = (h.connectors || []).map((c: Ev) => ({
      id: c.id, label: c.label, available: !!c.available, detail: c.detail || '', model: c.model || '', kind: c.kind || '', path: c.path || '',
    }));
    this.connector = h.connector || this.settings['agent.connector'] || this.connectors.find(c => c.available)?.id || '';
    this.clients = h.clients || [];
    this.hotkey = h.hotkey || '';
    this.pttKey = h.ptt_hotkey || '';
    const lang = (this.settings['ui.lang'] || h.lang) as Lang;
    if (lang === 'en' || lang === 'tr') this.setLang(lang, false);
    if (h.running && this.run === 'idle') { this.goRun('running'); this.title = this.tr('working'); }
    // first run: offer to connect Antigravity when it is installed but not configured
    const ag = this.clients.find((c: Ev) => c.id === 'antigravity');
    if (ag && !ag.configured && this.connect === 'hidden' && store('connect.dismissed') !== '1') this.connect = 'offer';
    if (ag?.configured && this.connect === 'offer') this.connect = 'hidden';
  }

  private onRunStart(ev: Ev): void {
    clearTimeout(this.resultTimer);
    this.goRun('running');
    this.external = ev.connector === 'external';
    this.title = this.external ? this.tr('external') : this.pendingTitle || this.tr('opening');
    this.pendingTitle = '';
    this.steps = [];
    this.agentText = '';
    this.result = null;
    this.pt = null;
    this.startedAt = performance.now();
    this.menu = null;
    if (this.connect === 'ok') this.connect = 'hidden';
    if (this.settings['ui.auto_compact'] === false || this.settings['ui.live'] === true) this.panel = true;
  }

  private onAction(ev: Ev): void {
    const label = actLabel(this.lang, ev.label || ev.text || ev.kind || '');
    for (const s of this.steps) if (s.status === 'live') s.status = 'ok';
    this.steps.push({ n: (this.steps[this.steps.length - 1]?.n ?? 0) + 1, kind: ev.kind || '', label, status: 'live' });
    if (this.steps.length > 120) this.steps.splice(0, this.steps.length - 120);
    this.title = label;
    if (Array.isArray(ev.pt)) this.pt = [ev.pt[0], ev.pt[1]];
    if (this.run === 'idle' || this.run === 'done' || this.run === 'stopped' || this.run === 'error') this.goRun('running');
  }

  private onResult(ev: Ev): void {
    const r = ev.result || {};
    const s = [...this.steps].reverse().find(x => x.status === 'live');
    if (!s) return;
    s.ms = typeof r.ms === 'number' ? r.ms : undefined;
    s.status = r.status === 'ok' ? 'ok' : r.status === 'skipped' ? 'skip' : 'fail';
    if (s.status === 'fail') s.note = r.error || r.reason || '';
  }

  /** v1.2 live view: the model's thinking steps and the tools it calls (Antigravity). */
  private onLive(ev: Ev): void {
    if (!this.busy && ev.k !== 'session') return;
    if (ev.k === 'think') {
      const s = Math.max(0, Number(ev.ms) || 0);
      const said = String(ev.text || '').trim();
      this.liveStep('think', said ? said.split('\n')[0].slice(0, 90) : this.tr('live_think'), s);
    } else if (ev.k === 'tool') {
      if (String(ev.detail) === 'screen') this.liveStep('look', this.tr('live_look'));
    } else if (ev.k === 'session') {
      this.liveStep('session', ev.hot ? this.tr('live_hot').replace('{n}', String(ev.n || 1)) : this.tr('live_spare'));
    }
  }

  /** A finished line in the activity list that is not a screen action (thinking, a look). */
  liveStep(kind: string, label: string, ms?: number): void {
    for (const s of this.steps) if (s.status === 'live') s.status = 'ok';
    this.steps.push({ n: (this.steps[this.steps.length - 1]?.n ?? 0) + 1, kind, label, status: 'ok', ms, note: kind });
    if (this.steps.length > 120) this.steps.splice(0, this.steps.length - 120);
  }

  private onInfo(ev: Ev): void {
    if (ev.tool) {
      // a connector's tool call ("→ act: click, type")
      if (this.busy) this.title = String(ev.text || '').replace(/^→\s*/, '');
      return;
    }
    const text = codeText(this.lang, ev.code, ev.text || '');
    if (!text) return;
    if (ev.level === 'warning' && this.busy) { this.title = text.slice(0, 120); return; }
    this.toast(text, ev.code === 'settings_saved' || ev.code === 'new_chat' ? 'ok' : 'info');
  }

  private onRunEnd(ev: Ev): void {
    for (const s of this.steps) if (s.status === 'live') s.status = ev.ok === false ? 'fail' : 'ok';
    const status: string = ev.status || (ev.ok ? 'done' : 'error');
    const next: Run = status === 'done' ? 'done' : status === 'stopped' ? 'stopped' : 'error';
    this.goRun(next);
    this.confirm = null;
    this.ask = null;
    const text = next === 'done'
      ? (ev.summary || this.tr('done'))
      : next === 'stopped' ? this.tr('stopped')
        : codeText(this.lang, ev.code, ev.summary || this.tr('failed'));
    this.title = next === 'done' ? this.tr('done') : next === 'stopped' ? this.tr('stopped') : this.tr('failed');
    const external = this.external;
    this.result = { status: next, text: String(text).slice(0, 600), code: ev.code || '', steps: ev.steps ?? this.steps.length, ms: ev.duration_ms || Math.round(performance.now() - this.startedAt) };
    if (next === 'done') this.settle++;
    else if (next === 'error') this.shake++;
    clearTimeout(this.resultTimer);
    // calm exit: done → back to idle after a while; external MCP sessions leave no card
    const after = external && next === 'done' ? 1600 : next === 'done' ? 7000 : next === 'stopped' ? 2600 : 12000;
    this.resultTimer = window.setTimeout(() => this.dismissResult(), after);
    if (this.thenDeaf) {
      this.thenDeaf = false;
      if (next === 'done') void this.goDeaf(false);
    }
  }

  dismissResult(): void {
    clearTimeout(this.resultTimer);
    this.result = null;
    if (!this.busy) {
      this.goRun('idle');
      this.title = '';
    }
  }

  private onConnectResult(ev: Ev): void {
    if (ev.client !== 'antigravity' && this.connect === 'hidden') {
      this.toast(ev.ok ? this.tr('connected') : `${this.tr('connect_failed')}: ${codeText(this.lang, ev.code, ev.detail || '')}`, ev.ok ? 'ok' : 'error');
      return;
    }
    if (ev.ok) {
      this.connect = 'ok';
      this.connectMsg = this.tr('connected');
      store('connect.dismissed', '1');
      setTimeout(() => { if (this.connect === 'ok') this.connect = 'hidden'; }, 9000);
    } else {
      this.connect = 'fail';
      this.connectMsg = `${this.tr('connect_failed')}: ${codeText(this.lang, ev.code, ev.detail || '')}`;
    }
  }

  private onModels(ev: Ev): void {
    const id = String(ev.connector || '');
    if (!id) return;
    clearTimeout(this.agentTimers['m:' + id]);
    const list: ModelOpt[] = (Array.isArray(ev.models) ? ev.models : [])
      .filter((m: Ev) => m && typeof m.id === 'string' && m.id)
      .map((m: Ev) => ({ id: String(m.id), label: String(m.label || m.id) }));
    const selected = typeof ev.selected === 'string' ? ev.selected : (this.models[id]?.selected ?? '');
    this.models = { ...this.models, [id]: { list, selected, recommended: String(ev.recommended || ''), error: ev.error ? String(ev.error) : '', loading: false } };
    this.connectors = this.connectors.map(c => (c.id === id ? { ...c, model: selected } : c));
  }

  private onUsage(ev: Ev): void {
    const id = String(ev.connector || '');
    if (!id) return;
    clearTimeout(this.agentTimers['u:' + id]);
    const num = (v: unknown) => (typeof v === 'number' && isFinite(v) ? v : null);
    const items: UsageItem[] = (Array.isArray(ev.items) ? ev.items : []).map((it: Ev) => {
      let rem = num(it.remaining_pct);
      const used = num(it.used_pct);
      if (rem === null && used !== null) rem = 100 - used;
      return {
        label: String(it.label || ''), remaining_pct: rem === null ? null : Math.max(0, Math.min(100, rem)), used_pct: used,
        resets_at: typeof it.resets_at === 'string' ? it.resets_at : null, resets_in_s: num(it.resets_in_s), detail: String(it.detail || ''),
      };
    });
    this.usage = { ...this.usage, [id]: { items, note: String(ev.note || ''), error: ev.error ? String(ev.error) : '', updated_at: Number(ev.updated_at) || 0, loading: false, received: Date.now() } };
  }

  private onSetup(ev: Ev): void {
    const id = String(ev.connector || '');
    if (!id) return;
    this.setup = { ...this.setup, [id]: { action: String(ev.action || ''), state: String(ev.state || ''), detail: String(ev.detail || '') } };
  }

  private onVoiceState(ev: Ev): void {
    const prev = this.voice.state;
    this.voice = { state: ev.state, pct: ev.pct, stage: ev.stage, code: ev.code, message: ev.message, size_mb: ev.size_mb };
    if ((ev.state === 'installed' || ev.state === 'ready') && prev === 'downloading') {
      this.voiceCard = false;
      this.toast(this.tr('voice_ready', { key: this.pttLabel() }), 'ok');
    }
    if (ev.state === 'downloading' || (ev.state === 'error' && prev === 'downloading')) this.voiceCard = true;
  }

  pttLabel(): string {
    return (this.pttKey || 'alt+shift+space').split('+').map(p => p.length > 1 ? p[0].toUpperCase() + p.slice(1) : p.toUpperCase()).join('+');
  }

  // ───────────────────────── UI → engine ─────────────────────────

  setLang(l: Lang, persist = true): void {
    this.lang = l;
    store('lang', l);
    document.documentElement.lang = l;
    if (persist) this.send({ type: 'settings', values: { 'ui.lang': l } });
  }

  setSetting(key: string, value: unknown): void {
    this.settings = { ...this.settings, [key]: value };
    if (key === 'ui.lang') { this.setLang(value as Lang); return; }
    this.send({ type: 'settings', values: { [key]: value } });
  }

  /** What phase's tasks left on disk (settings → Temizlik). */
  loadStorage(): void { this.send({ type: 'storage' }); }

  cleanStorage(): void {
    this.cleaning = true;
    this.send({ type: 'storage_clean' });
  }

  submit(): void {
    const text = this.draft.trim();
    if (this.run === 'paused' && !text) { this.send({ type: 'resume' }); this.goRun('running'); this.title = this.tr('working'); return; }
    if (this.busy && !text) { this.stop(); return; }
    if (!text) return;
    if (wantsQuit(normSpeech(text)) && text.length < 50) { this.draft = ''; this.quitApp(); return; }
    const first = beforeDeaf(text);
    if (first) { this.draft = ''; this.runTask(first); this.thenDeaf = true; return; }
    if (wantsDeaf(normSpeech(text)) && text.length < 40) { this.draft = ''; void this.goDeaf(); return; }
    // while busy: the new text replaces the running task (v1.0)
    this.draft = '';
    this.runTask(text);
  }

  /** Start a run. `spoken`: the task came from the microphone — its words become the title. */
  runTask(text: string, spoken = false, join = false): void {
    this.ranTask = true;
    if (!join) this.thenDeaf = false;
    this.quiet();
    if (this.speakHow === 'natural' && asks(text)) this.send({ type: 'tts_warm' });
    this.send({ type: 'run', task: text, connector: this.connector, ...(join ? { join: true } : {}) });
    this.lastSpoken = spoken ? { text, at: performance.now() } : null;
    this.menu = null;
    // optimistic: the engine answers with run_start right away
    this.goRun('running');
    this.external = false;
    this.pendingTitle = spoken ? `“${text.length > 90 ? text.slice(0, 88) + '…' : text}”` : '';
    this.title = this.pendingTitle || this.tr('opening');
    this.steps = [];
    this.result = null;
    this.agentText = '';
    this.startedAt = performance.now();
  }

  stop(): void {
    this.quiet();
    this.thenDeaf = false;
    if (!this.busy) return;
    this.send({ type: 'stop' });
    this.title = this.tr('stopped');
  }

  replyConfirm(allow: boolean, always = false): void {
    if (!this.confirm) return;
    this.send({ type: 'confirm_reply', id: this.confirm.id, allow, always });
    this.confirm = null;
  }

  answer(text: string): void {
    this.send({ type: 'answer', text });
    this.ask = null;
    if (this.busy) this.liveStep('answer', text.slice(0, 90));
  }

  selectConnector(id: string, keepMenu = false): void {
    this.connector = id;
    if (!keepMenu) this.menu = null;
    this.send({ type: 'select_connector', id });
  }

  /** Ask the engine for a connector's models and remaining quota (settings → Agent). */
  loadAgent(id: string): void {
    if (!id) return;
    const m = this.models[id];
    const u = this.usage[id];
    this.models = { ...this.models, [id]: { list: m?.list ?? [], selected: m?.selected ?? this.connectors.find(c => c.id === id)?.model ?? '', recommended: m?.recommended ?? '', error: '', loading: true } };
    this.usage = { ...this.usage, [id]: { items: u?.items ?? [], note: u?.note ?? '', error: '', updated_at: u?.updated_at ?? 0, loading: true, received: u?.received ?? 0 } };
    this.send({ type: 'list_models', connector: id });
    this.send({ type: 'get_usage', connector: id });
    // no answer (older engine / agent hangs): stop the shimmer after a while
    for (const k of ['m:' + id, 'u:' + id]) {
      clearTimeout(this.agentTimers[k]);
      this.agentTimers[k] = window.setTimeout(() => {
        if (k[0] === 'm' && this.models[id]?.loading) this.models = { ...this.models, [id]: { ...this.models[id], loading: false, error: this.models[id].error || this.tr('no_answer') } };
        if (k[0] === 'u' && this.usage[id]?.loading) this.usage = { ...this.usage, [id]: { ...this.usage[id], loading: false, error: this.usage[id].error || this.tr('no_answer') } };
      }, 20000);
    }
  }

  selectModel(id: string, model: string): void {
    const m = this.models[id];
    if (m) this.models = { ...this.models, [id]: { ...m, selected: model } };
    this.connectors = this.connectors.map(c => (c.id === id ? { ...c, model } : c));
    this.send({ type: 'select_model', connector: id, model });
  }

  /** "Bağlantıyı test et": installed → runs → signed in → phase's MCP server → warm agent. */
  testConnector(id: string): void {
    this.tests = { ...this.tests, [id]: { checks: [], done: false } };
    this.send({ type: 'test_connector', connector: id });
  }

  setupConnector(id: string, action: 'login' | 'install'): void {
    this.setup = { ...this.setup, [id]: { action, state: 'pending', detail: '' } };
    this.send({ type: 'setup_connector', connector: id, action });
  }

  connectClient(id: string): void {
    if (id === 'antigravity') { this.connectAntigravity(); return; }
    this.send({ type: 'connect_client', client: id });
  }

  openSettings(tab: SettingsTab = this.settingsTab): void {
    this.settingsTab = tab;
    if (this.menu !== 'settings') this.menu = 'settings';
    if (tab === 'agent') this.loadAgent(this.connector);
  }

  connectAntigravity(): void {
    this.connect = 'busy';
    this.send({ type: 'connect_client', client: 'antigravity' });
  }

  dismissConnect(): void {
    this.connect = 'hidden';
    store('connect.dismissed', '1');
  }

  toggleMenu(m: Exclude<Menu, null>): void {
    this.menu = this.menu === m ? null : m;
    if (this.menu === 'connector') this.send({ type: 'get_state', refresh: true });
    if (this.menu === 'settings' && this.settingsTab === 'agent') this.loadAgent(this.connector);
  }

  togglePanel(): void {
    this.panel = !this.panel;
    if (this.panel) this.menu = null;
  }

  toast(text: string, kind: Toast['kind'] = 'info'): void {
    if (!text) return;
    const id = ++this.toastId;
    this.toasts = [...this.toasts.filter(x => x.text !== text).slice(-1), { id, text, kind }];
    setTimeout(() => { this.toasts = this.toasts.filter(x => x.id !== id); }, kind === 'error' ? 6000 : 3200);
  }

  escape(): boolean {
    if (this.mic === 'listening' || this.mic === 'arming') { void this.cancelMic(); return true; }
    if (this.handsFree && !this.busy && !this.confirm && !this.ask) { void this.stopHandsFree(); return true; }
    if (this.menu) { this.menu = null; return true; }
    if (this.voiceCard && this.voice.state !== 'downloading') { this.voiceCard = false; return true; }
    if (this.busy) { this.stop(); return true; }
    if (this.result) { this.dismissResult(); return true; }
    if (this.panel) { this.panel = false; return true; }
    return false;
  }

  // ───────────────────────── voice ─────────────────────────

  private voiceUsable(): boolean {
    const s = this.voice.state;
    if (s === 'installed' || s === 'ready' || s === 'starting') return true;
    if (TEST && s === 'unknown') return false;
    this.voiceCard = true;
    if (s === 'unknown') this.send({ type: 'voice_status' });
    return false;
  }

  /** Mic button pressed / push-to-talk key down. A tap toggles hands-free listening; holding
   *  is push-to-talk (release → what was said runs right away). */
  async micDown(source: 'button' | 'hotkey'): Promise<void> {
    if (this.handsFree) { this.hfToggledAt = performance.now(); await this.stopHandsFree(); return; }
    if (this.mic !== 'off') return;
    this.warm('mic');
    this.quiet();
    const browser = this.browserStt();
    if (this.sttOk === null && browser) this.send({ type: 'stt_warm' }); // a tap is coming: start the browser early
    const viaBrowser = browser && this.sttOk === true;
    if (!viaBrowser && this.sttOk !== null && !this.voiceUsable()) return;
    if (!this.goMic('arming')) return;
    this.micSource = source;
    this.micDownAt = performance.now();
    this.tapMode = false;
    this.micHint = '';
    this.pttStt = viaBrowser;
    this.pttFinals = [];
    this.pttPartial = '';
    clearTimeout(this.warmTimer);
    if (viaBrowser) this.send({ type: 'stt_start', lang: this.sttLang() });
    else if (this.voiceInstalled()) {
      // whisper is only needed when the browser recognizer is off/broken — or, before it has been
      // tried, when this press turns out to be push-to-talk (a tap listens through the browser)
      if (!browser) this.send({ type: 'voice_warm' });
      else this.warmTimer = window.setTimeout(() => { if (this.mic === 'listening' || this.mic === 'arming') this.send({ type: 'voice_warm' }); }, 380);
    }
    this.rec.onLevel = l => { this.level = this.level * 0.45 + l * 0.55; };
    try {
      await this.rec.start();
    } catch (e) {
      if ((this.mic as Mic) !== 'arming') return; // released / cancelled while opening: no error
      this.goMic('off');
      this.micError(e);
      return;
    }
    if ((this.mic as Mic) !== 'arming') { await this.rec.cancel(); return; } // released / cancelled meanwhile
    this.goMic('listening');
    clearTimeout(this.maxTimer);
    this.maxTimer = window.setTimeout(() => { if (this.mic === 'listening') void this.finishMic(true); }, 60_000);
  }

  private hfToggledAt = -1e9;

  /** Mic button released / push-to-talk key up. */
  async micUp(source: 'button' | 'hotkey'): Promise<void> {
    if (performance.now() - this.hfToggledAt < 600) return; // this press switched hands-free off
    if (source !== this.micSource) return;
    const held = performance.now() - this.micDownAt;
    if (this.mic === 'arming' || (this.mic === 'listening' && held < 350)) {
      // a tap: no push-to-talk — listen hands-free instead
      clearTimeout(this.maxTimer);
      clearTimeout(this.warmTimer);
      this.goMic('off');
      this.mic = 'off';
      if (this.pttStt) { this.pttStt = false; this.send({ type: 'stt_stop' }); }
      await this.rec.cancel();
      this.level = 0;
      await this.startHandsFree();
      return;
    }
    if (this.mic !== 'listening') return;
    if (this.pttStt) { await this.finishBrowserPtt(); return; }
    if (!this.voiceUsable()) { await this.cancelMic(); return; }
    await this.finishMic(this.settings['voice.auto_submit'] !== false);
  }

  async cancelMic(): Promise<void> {
    clearTimeout(this.maxTimer);
    this.tapMode = false;
    this.micHint = '';
    if (this.pttStt) { this.pttStt = false; this.send({ type: 'stt_stop' }); }
    await this.rec.cancel();
    this.mic = 'off';
    this.level = 0;
  }

  /** Browser recognition is allowed (setting) and not known to be broken. */
  private browserStt(): boolean {
    const eng = this.settings['voice.engine'] || 'auto';
    return eng !== 'whisper' && this.sttOk !== false && !TEST_NO_BROWSER;
  }

  private voiceInstalled(): boolean {
    const s = this.voice.state;
    return s === 'installed' || s === 'ready' || s === 'starting';
  }

  private sttLang(): string {
    const v = String(this.settings['voice.lang'] || '');
    // not chosen: Turkish with the Turkish interface, else what the computer is set to
    const tag = (v && v !== 'auto' && tagOf(v)) || (this.lang === 'tr' ? 'tr-TR' : tagOf(navigator.language || '') || 'en-US');
    setSpoken(tag);
    return tag;
  }

  /** Push-to-talk released (browser recognition): the last words arrive with the final result. */
  private async finishBrowserPtt(): Promise<void> {
    clearTimeout(this.maxTimer);
    this.goMic('transcribing');
    this.send({ type: 'stt_stop' });
    // v1.6: the agent starts on what is there; the last words are confirmed below
    const sofar = [...this.pttFinals, this.pttPartial].join(' ').trim();
    const ahead = !!sofar && !this.busy && this.settings['voice.auto_submit'] !== false && !this.draft.trim() && !wantsQuit(normSpeech(sofar)) && !wantsDeaf(normSpeech(sofar)) && !isNoise(normSpeech(sofar));
    if (ahead) this.send({ type: 'early', task: sofar, start: true });
    this.ranTask = false;
    try {
      await this.endPtt();
    } finally {
      if (ahead && !this.ranTask) this.send({ type: 'early_off' });
    }
  }

  private async endPtt(): Promise<void> {
    await new Promise<void>(res => {
      const t = setTimeout(res, 1600);
      this.pttEnded = () => { clearTimeout(t); res(); };
    });
    this.pttEnded = null;
    this.pttStt = false;
    await this.rec.cancel();
    this.level = 0;
    this.mic = 'off';
    const text = (this.pttFinals.join(' ').trim() || this.pttPartial).trim();
    this.pttFinals = [];
    this.pttPartial = '';
    if (!text) { this.toast(this.tr('heard_nothing'), 'info'); return; }
    if (wantsQuit(normSpeech(text))) { this.quitApp(); return; }
    const first = this.settings['voice.auto_submit'] === false ? '' : beforeDeaf(text);
    if (first) { this.ack++; this.runTask(first, true); this.thenDeaf = true; return; }
    if (wantsDeaf(normSpeech(text))) { void this.goDeaf(); return; }
    if (this.settings['voice.auto_submit'] === false) {
      this.draft = this.draft.trim() ? `${this.draft.trim()} ${text}` : text;
      return;
    }
    const task = this.draft.trim() ? `${this.draft.trim()} ${text}` : text;
    this.draft = '';
    this.ack++;
    this.runTask(task, true);
  }

  // ── ahead of the last word (v1.6) ──
  // Google's final result comes 0.6–1 s after the last word. The words before it hardly change any
  // more once they stand still: the screen is read while the user speaks, the agent gets the
  // sentence when it sounds whole and has stood still for 0.4 s (what it wants to do waits in the
  // engine until the sentence is final), and an instant command is simply done.
  private heard = ''; // what the recognizer hears right now, not final
  private heardAt = 0;
  private lastFinal = 0;
  private earlyTimer = 0;
  private earlyFor = ''; // the sentence the engine was told about
  private earlyRuns = false; // … and the agent is at it
  private plan: { task: string; kind: string; hold: number } | null = null;
  private used = ''; // words of the current utterance that were acted on already
  private ranTask = false;
  private wordsSent = false; // v1.9: the engine may have done a part of this sentence
  private lastTalk = { n: '', at: 0 };
  private thenDeaf = false; // v1.8: "… yap, sonra kendini kapat"

  /** The sentence so far. */
  private soFar(): string {
    const t = [...this.sttBuf, unused(this.heard, this.used).rest].join(' ').trim();
    return beforeDeaf(t) || t;
  }

  /** Is this a sentence for the engine at all (not a "tamam", a goodbye, an answer)? */
  private isTask(t: string): boolean {
    const n = normSpeech(t);
    return !!n && this.handsFree && !this.busy && !this.ask && !this.confirm && !FILLERS.has(n) && !YES.has(n) && !NO.has(n) && !STOP.has(n)
      && !isNoise(n) && !isThanks(n) && !speakWish(n) && !wantsQuit(n) && !wantsDeaf(n);
  }

  private onWords(text: string): void {
    if (text === this.heard) return;
    const first = !this.heard;
    this.heard = text;
    this.heardAt = performance.now();
    clearTimeout(this.earlyTimer);
    if (this.busy) return;
    if (first) this.send({ type: 'prepare' });
    // v1.9: the engine does what is complete of it while the user goes on
    const t = this.soFar();
    if (t.includes(' ') && this.settings['voice.auto_submit'] !== false && !this.draft.trim() && this.isTask(t)) {
      this.send({ type: 'words', task: t });
      this.wordsSent = true;
    }
    this.earlyTimer = window.setTimeout(() => this.tryEarly(false), 230);
  }

  private tryEarly(start: boolean): void {
    clearTimeout(this.earlyTimer);
    const t = this.soFar();
    if (!t || !this.isTask(t) || !soundsFinished(t)) return;
    // v1.9: words that ask for nothing are no task yet, however finished they sound
    if (!asksFor(normSpeech(t))) return;
    if (this.earlyFor !== t || (start && !this.earlyRuns)) {
      this.earlyFor = t;
      this.earlyRuns = start;
      if (!start) this.plan = null;
      this.send({ type: 'early', task: t, ...(start ? { start: true } : {}) });
    }
    if (!start) this.earlyTimer = window.setTimeout(() => { if (this.plan?.task !== this.soFar() || this.plan.kind === 'agent') this.tryEarly(true); }, 180);
  }

  /** What the engine would do with it. */
  private onPlan(ev: Ev): void {
    this.plan = { task: String(ev.task || ''), kind: String(ev.kind || ''), hold: Number(ev.hold) || 0 };
    if (!this.handsFree || this.plan.kind !== 'quick') return;
    if (this.sttBuf.length && !this.heard) {
      // the words are final already: only a breath more
      if (this.plan.task === this.soFar()) { clearTimeout(this.sttMerge); this.sttMerge = window.setTimeout(() => this.flushStt(), Math.max(20, 130 - (performance.now() - this.lastFinal))); }
      return;
    }
    if (!this.plan.hold || this.plan.task !== this.soFar()) return;
    clearTimeout(this.earlyTimer);
    this.earlyTimer = window.setTimeout(() => {
      const t = this.soFar();
      if (this.plan?.task !== t || !this.isTask(t)) return;
      this.used = [this.used, normSpeech(unused(this.heard, this.used).rest)].filter(Boolean).join(' ');
      this.sttBuf = [];
      clearTimeout(this.sttMerge);
      this.hearing = false;
      this.say(t, 'instant');
    }, Math.max(0, this.plan.hold - (performance.now() - this.heardAt)));
  }

  /** The sentence is complete (or good enough): act on it. */
  private say(t: string, how: string): void {
    clearTimeout(this.earlyTimer);
    const told = !!this.earlyFor || this.wordsSent;
    const now = performance.now();
    if (this.heardAt) this.send({ type: 'spoken', note: `${how} · ${Math.round(now - this.heardAt)} ms after the last word${this.lastFinal > this.heardAt ? ` (final after ${Math.round(this.lastFinal - this.heardAt)})` : ''} · ${this.earlyRuns ? 'the agent had it already' : told ? 'planned ahead' : 'nothing ahead'}` });
    this.ranTask = false;
    this.onSpoken(t);
    if (told && !this.ranTask) this.send({ type: 'early_off' });
    this.wordsSent = false;
    this.earlyFor = '';
    this.earlyRuns = false;
    this.plan = null;
  }

  private forget(): void {
    clearTimeout(this.earlyTimer);
    if (this.earlyFor || this.wordsSent) this.send({ type: 'early_off' });
    this.wordsSent = false;
    this.earlyFor = '';
    this.earlyRuns = false;
    this.plan = null;
    this.heard = '';
    this.used = '';
  }

  /** Events of the browser recognizer. */
  private onStt(ev: Ev): void {
    const st = String(ev.state || '');
    if (st === 'listening') {
      this.sttLive = true;
      this.sttOk = true;
      this.sttNetErrors = 0;
      clearTimeout(this.sttTimer);
      return;
    }
    if ((st === 'unavailable' || st === 'error') && !this.pttStt && !this.handsFree) {
      // waiting for "hey …" (or learning it): quiet about hiccups, the page starts again by itself
      const why = String(ev.error || ev.reason || '');
      if (st === 'error' && ['no-speech', 'aborted', 'network'].includes(why)) return;
      if (this.teaching === 'listen') this.endTeach('missed');
      if (this.standby || this.settings['voice.wake'] === true) {
        console.info('wake word: recognizer', why);
        this.standby = false;
        this.wakeTrouble = true;
        window.setTimeout(() => { this.wakeTrouble = false; }, 45_000);
      }
      return;
    }
    if (st === 'unavailable') { void this.sttFallback(String(ev.reason || 'unavailable')); return; }
    if (st === 'error') {
      const e = String(ev.error || '');
      if (e === 'no-speech' || e === 'aborted') return;
      if (e === 'network') {
        // a hiccup: the page restarts by itself; three in a row → whisper
        if (++this.sttNetErrors < 3 && this.sttLive) return;
        // no connection (the computer has just woken up, the router restarts): the page keeps
        // trying by itself; without whisper there is nothing better than waiting for it
        if (this.handsFree && !['installed', 'ready'].includes(this.voice.state)) {
          if (this.sttNetErrors === 3) this.toast(this.tr('no_net'), 'warn');
          return;
        }
      }
      void this.sttFallback(e || 'error');
      return;
    }
    if (st === 'ended') {
      if (this.pttEnded) this.pttEnded();
      return;
    }
    let text = String(ev.text || '').trim();
    if (this.pttStt) {
      if (st === 'partial' && !this.pttPartial && !this.pttFinals.length && !this.busy) this.send({ type: 'prepare' });
      if (st === 'final' && text) { this.pttFinals.push(text); this.pttPartial = ''; }
      else if (st === 'partial') this.pttPartial = text;
      return;
    }
    if (this.teaching === 'listen') {
      if (st === 'final' && text) this.taught(text, ev.alts);
      return;
    }
    if (!this.handsFree) {
      if (this.standby && text) {
        const rest = this.calledIn(text, ev.alts);
        if (rest !== null) this.wake(rest, st === 'final');
      }
      return;
    }
    if (this.sttMode !== 'browser') return;
    if (st === 'speech' && this.speaking) return; // (its own voice)
    if ((st === 'partial' || st === 'final') && text) {
      const mine = this.notMine(text, st === 'final');
      if (mine === null) {
        if (st === 'final') { this.heard = ''; if (!this.sttBuf.length) this.hearing = false; }
        return;
      }
      text = mine;
    }
    if (st === 'speech' || st === 'partial') {
      if (!this.hearing) { this.warm('speech'); this.speechAt = performance.now(); }
      this.hearing = true;
      this.hfLastSpeech = performance.now();
      clearTimeout(this.sttMerge); // still talking: the sentence is not over
      if (st === 'partial' && this.sttBuf.length) this.sttMerge = window.setTimeout(() => this.flushStt(), 1400);
      if (st === 'partial' && !this.wakeCut) {
        this.onWords(text);
        // only the words that were done already: nobody is speaking any more
        if (this.used && !unused(text, this.used).rest) this.hearing = false;
      }
      return;
    }
    if (st === 'final' && text) {
      this.hfLastSpeech = performance.now();
      if (this.wakeCut) {
        // the sentence that woke phase: only what comes after its name
        this.wakeCut = false;
        text = this.calledIn(text, ev.alts) ?? text;
        if (!text) { this.hearing = false; return; }
      }
      this.lastFinal = performance.now();
      if (!this.heardAt || !this.heard) this.heardAt = this.lastFinal;
      this.heard = '';
      if (this.used) {
        // v1.6: (part of) it was done while the recognizer was still thinking about it
        const u = unused(text, this.used);
        this.used = u.left;
        text = u.rest;
        if (!text || isNoise(normSpeech(text))) { if (!this.sttBuf.length) this.hearing = false; return; }
      }
      this.sttBuf.push(text);
      clearTimeout(this.sttMerge);
      // a short pause can split one sentence into two results: wait a breath before acting —
      // longer when the sentence is not finished yet ("…bilim kurgu filmi" → "…aç") (v1.1)
      const all = this.sttBuf.join(' ');
      // v1.5: a longer instruction: people take breath in the middle of it (its second half used to
      // interrupt the first)
      const long = hasParts(all);
      const done = soundsFinished(all);
      const instant = done && this.plan?.task === all && this.plan.kind === 'quick';
      this.sttMerge = window.setTimeout(() => this.flushStt(), instant ? 130 : done ? (long ? 720 : 380) : long ? 1700 : 1300);
      // the agent starts while this breath is waited for
      if (done && !instant) this.tryEarly(true);
    }
  }

  private flushStt(): void {
    clearTimeout(this.sttMerge);
    const t = this.sttBuf.join(' ').trim();
    this.sttBuf = [];
    this.hearing = false;
    if (t && this.handsFree) this.say(t, 'final');
  }

  /** The browser recognizer is not usable: continue with whisper (if installed). */
  private async sttFallback(reason: string): Promise<void> {
    console.info('stt fallback:', reason);
    this.sttOk = false;
    // phase runs for weeks: what does not work now may work again in a minute
    if (reason !== 'unsupported' && reason !== 'no_browser') window.setTimeout(() => { if (this.sttOk === false) this.sttOk = null; }, 90_000);
    this.sttLive = false;
    clearTimeout(this.sttTimer);
    this.send({ type: 'stt_stop' });
    if (this.pttStt) {
      this.pttStt = false;
      if (this.pttEnded) this.pttEnded();
    }
    if (this.handsFree && this.sttMode === 'browser') {
      if (!this.hf) { await this.stopHandsFree(); this.toast(this.tr('voice_failed'), 'error'); return; }
      if (!this.voiceUsable()) { await this.stopHandsFree(); return; }
      this.useWhisper();
    }
  }

  private useWhisper(): void {
    this.sttMode = 'whisper';
    this.send({ type: 'voice_warm' });
    const rate = this.hf?.rate || 16000;
    const seg = new Segmenter(rate);
    seg.onStart = () => { if (!this.hearing) { this.warm('speech'); this.speechAt = performance.now(); } this.hearing = true; this.hfLastSpeech = performance.now(); };
    seg.onDrop = () => { this.hearing = false; };
    seg.onUtterance = (pcm, r) => {
      this.hearing = false;
      this.hfLastSpeech = performance.now();
      this.hfQueue.push(utteranceWav(pcm, r));
      void this.hfPump();
    };
    this.hfSeg = seg;
  }

  private micError(e: unknown): void {
    const code = (e as { code?: MicError }).code || 'failed';
    this.toast(this.tr(code === 'denied' ? 'voice_mic_denied' : code === 'missing' ? 'voice_mic_missing' : 'voice_failed'), 'error');
  }

  private async finishMic(autoSubmit: boolean): Promise<void> {
    clearTimeout(this.maxTimer);
    this.tapMode = false;
    this.micHint = '';
    this.autoSubmit = autoSubmit;
    if (!this.goMic('transcribing')) return;
    const rec = await this.rec.stop();
    this.level = 0;
    if (!rec) { this.mic = 'off'; this.toast(this.tr('heard_nothing'), 'info'); return; }
    try {
      const text = await this.transcribeWav(rec.wav);
      if (text === null) return;
      if (!text) this.toast(this.tr('heard_nothing'), 'info');
      else if (this.autoSubmit) {
        const task = this.draft.trim() ? `${this.draft.trim()} ${text}` : text;
        this.draft = '';
        this.ack++;
        this.runTask(task, true);
      } else {
        this.draft = this.draft.trim() ? `${this.draft.trim()} ${text}` : text;
      }
    } finally {
      this.mic = 'off';
    }
  }

  /** WAV → text through the local whisper server; null after an error (already shown). */
  private async transcribeWav(wav: Blob): Promise<string | null> {
    try {
      const r = await transcribe(wav, TOKEN);
      if (r.error) {
        if (r.error === 'voice_missing') { this.voice = { state: 'missing' }; this.voiceCard = true; }
        else this.toast(`${this.tr('voice_failed')}: ${r.message || r.error}`, 'error');
        return null;
      }
      return (r.text || '').trim();
    } catch (e) {
      this.toast(`${this.tr('voice_failed')}: ${(e as Error).message}`, 'error');
      return null;
    }
  }

  // ── hands-free ──

  async startHandsFree(): Promise<void> {
    if (this.handsFree) return;
    const browser = this.browserStt();
    if (!browser && !this.voiceUsable()) return;
    if (this.mic !== 'off') await this.cancelMic();
    this.menu = null;
    this.handsFree = true; // the bar starts folding into the logo right away
    this.hearing = false;
    this.thinking = false;
    this.hfQueue = [];
    this.sttBuf = [];
    this.hfSeg = null;
    // our own microphone stream: the orb follows the voice (and whisper listens to it if needed)
    const rec = new Recorder();
    rec.onLevel = l => { this.level = this.level * 0.4 + l * 0.6; };
    rec.onChunk = b => this.hfSeg?.push(b);
    this.hf = rec;
    if (browser) {
      this.sttMode = 'browser';
      this.sttLive = this.standby; // it has been running for the wake word: no gap
      this.standby = false;
      this.send({ type: 'stt_start', lang: this.sttLang() });
      clearTimeout(this.sttTimer);
      this.sttTimer = window.setTimeout(() => {
        if (this.handsFree && this.sttMode === 'browser' && !this.sttLive) void this.sttFallback('timeout');
      }, 12000);
    }
    let micOk = true;
    try {
      await rec.start();
    } catch (e) {
      if (this.hf !== rec) return; // switched off while the microphone was opening
      micOk = false;
      if (this.sttMode !== 'browser') {
        this.hf = null;
        this.handsFree = false;
        this.micError(e);
        return;
      }
    }
    if (this.hf !== rec) { if (micOk) await rec.cancel(); return; } // switched off meanwhile
    // without our own stream the browser still listens (it opens the microphone itself); the
    // orb just has no level ring then
    if (!micOk) this.hf = null;
    if (!browser) this.useWhisper();
    this.hfLastSpeech = performance.now();
    clearInterval(this.hfTimer);
    this.hfTimer = window.setInterval(() => {
      // nobody spoke for 2 minutes: stop listening (the mic should not stay open forever);
      // called with "hey …": back to waiting for it after 40 s, without a word
      if (this.busy) this.hfLastSpeech = Math.max(this.hfLastSpeech, performance.now() - 20_000);
      const idle = performance.now() - this.hfLastSpeech;
      if (!this.handsFree || this.busy || this.hearing || this.thinking || this.ask || this.confirm) return;
      if (this.wokeAt && idle > 40_000) { void this.rest(); return; }
      if (idle > 120_000) {
        void this.stopHandsFree();
        this.toast(this.tr('hf_idle'), 'info');
      }
    }, 5000);
    const shown = Number(store('hf.hint') || '0');
    if (shown < 1) { store('hf.hint', String(shown + 1)); this.toast(this.tr('hf_on'), 'info'); }
  }

  async stopHandsFree(): Promise<void> {
    if (!this.handsFree) return;
    const rec = this.hf;
    this.hf = null;
    this.hfSeg = null;
    // "hey …" goes on listening with the same recognizer
    const keep = this.sttMode === 'browser' && this.settings['voice.wake'] === true && this.sttLive;
    if (this.sttMode === 'browser' && !keep) this.send({ type: 'stt_stop' });
    this.sttMode = null;
    this.wokeAt = 0;
    this.wakeCut = false;
    this.lastSpoken = null;
    clearTimeout(this.sttTimer);
    clearTimeout(this.sttMerge);
    this.sttBuf = [];
    this.forget();
    this.handsFree = false;
    this.hearing = false;
    this.hfQueue = [];
    clearInterval(this.hfTimer);
    this.level = 0;
    await rec?.cancel();
  }

  // ── spoken answers (v1.7) ──
  speaking = $state(false);
  voiceName = $state('');
  /** '' · 'fallback' (the natural voice did not come) · 'none' (no voice for this language) */
  voiceNote = $state<'' | 'fallback' | 'none'>('');
  private said = ''; // what is being said, or was a moment ago: the microphone hears it, too
  private saidUntil = 0;
  private hushUntil = 0;
  private sayId = 0;
  private sayTimer = 0;

  /** phase 1: the question runs over the screen and is answered by voice: no window for it. */
  get askSpoken(): boolean { return this.handsFree && this.settings['agent.answers'] !== false; }

  get speakHow(): string { return String(this.settings['voice.speak'] || 'natural'); }

  speak(text: string, exact = ''): void {
    if (this.speakHow === 'off' || this.settingsLoading()) return;
    const t = exact || speakable(text);
    if (!t) return;
    this.quiet();
    const id = ++this.sayId;
    this.said = t;
    this.saidUntil = performance.now() + 6000;
    if (this.speakHow === 'natural') {
      this.send({ type: 'tts_say', id, text: t, lang: this.sttLang() });
      // Edge may have to start first; it is not worth more than this
      this.sayTimer = window.setTimeout(() => { if (this.sayId === id && !this.speaking) { this.send({ type: 'tts_stop' }); this.sayHere(t, id, true); } }, 4500);
    } else this.sayHere(t, id, false);
  }

  private settingsLoading(): boolean { return !Object.keys(this.settings).length; }

  /** Be quiet at once. */
  quiet(): void {
    clearTimeout(this.sayTimer);
    if (this.said && (this.speaking || performance.now() < this.saidUntil)) this.saidUntil = performance.now() + 2500;
    if (this.sayId) {
      this.sayId++;
      if (this.speakHow === 'natural' || this.os !== 'windows') this.send({ type: 'tts_stop' });
      try { window.speechSynthesis?.cancel(); } catch { /* */ }
      if (this.speaking) this.send({ type: 'say_event', state: 'quiet' });
    }
    this.speaking = false;
  }

  private sayDone(): void {
    this.speaking = false;
    this.saidUntil = performance.now() + 2500; // the recognizer is a moment behind
  }

  private onTts(ev: Ev): void {
    const st = String(ev.state || '');
    if (st === 'ready') { this.voiceName = String(ev.voice || ''); if (this.voiceNote === 'fallback') this.voiceNote = ''; return; }
    if (ev.id !== undefined && ev.id !== null && Number(ev.id) !== this.sayId) return;
    if (st === 'start') { clearTimeout(this.sayTimer); this.speaking = true; this.voiceName = String(ev.voice || this.voiceName); this.voiceNote = ''; }
    else if (st === 'end') { if (this.speaking) this.sayDone(); }
    else if (st === 'unavailable' && ev.reason === 'no_local') { this.voiceNote = 'none'; this.said = ''; this.send({ type: 'say_event', state: 'start' }); }
    else if ((st === 'error' || st === 'unavailable') && ev.id !== undefined && ev.id !== null) {
      clearTimeout(this.sayTimer);
      this.sayHere(this.said, this.sayId, true);
    }
  }

  /** With a voice of this computer (the page's own speechSynthesis). */
  private async sayHere(t: string, id: number, instead: boolean): Promise<void> {
    const syn = window.speechSynthesis;
    let list = syn?.getVoices() ?? [];
    if (syn && !list.length) {
      await new Promise<void>(res => { const x = setTimeout(res, 900); syn.addEventListener('voiceschanged', () => { clearTimeout(x); res(); }, { once: true }); });
      list = syn.getVoices();
    }
    if (id !== this.sayId) return;
    const tag = this.sttLang().toLowerCase();
    const of = list.filter(v => base(v.lang.replace('_', '-')) === base(tag)).sort((a, b) => Number(b.lang.toLowerCase() === tag) - Number(a.lang.toLowerCase() === tag));
    const v = of.find(x => /natural/i.test(x.name)) || of.find(x => x.localService) || of[0];
    // the page itself has no voice on Linux: phase speaks with the system's, if there is one
    if (!v && this.os !== 'windows' && t) { this.voiceNote = instead ? 'fallback' : ''; this.send({ type: 'tts_say', local: true, id, text: t, lang: this.sttLang() }); return; }
    if (!v) { this.voiceNote = 'none'; this.said = ''; this.send({ type: 'say_event', state: 'start' }); return; }
    this.voiceName = v.name.replace(/^Microsoft /, '').replace(/ - .*$/, '');
    this.voiceNote = instead ? 'fallback' : '';
    const bits = sentences(t);
    let from = 0;
    bits.forEach((b, i) => {
      const u = new SpeechSynthesisUtterance(b);
      u.voice = v; u.lang = v.lang; u.rate = 1.12;
      const at = Math.max(from, t.indexOf(b, from)); // its place in the whole text
      from = at + b.length;
      u.onboundary = e => { if (id === this.sayId && (!e.name || e.name === 'word')) this.send({ type: 'say_event', state: 'word', at: at + (e.charIndex || 0) }); };
      u.onstart = () => { if (id === this.sayId) { this.speaking = true; if (!i) this.send({ type: 'say_event', state: 'start' }); } };
      u.onend = () => { if (id === this.sayId && i === bits.length - 1) { this.sayDone(); this.send({ type: 'say_event', state: 'end' }); } };
      u.onerror = () => { if (id === this.sayId) this.sayDone(); };
      syn.speak(u);
    });
  }

  /** What the microphone heard, without phase's own voice in it; null = nothing of the user's. */
  private notMine(text: string, final: boolean): string | null {
    const now = performance.now();
    if (now < this.hushUntil && HUSH.has(normSpeech(text))) return null; // its final result
    if (!this.said || (!this.speaking && now > this.saidUntil)) return text;
    const rest = withoutEcho(text, this.said);
    const n = normSpeech(rest);
    if (!n) return null;
    if (this.speaking) {
      if (HUSH.has(n)) { this.hushUntil = now + 3500; this.quiet(); return null; }
      // someone talks over it: listen to them
      if (final || n.split(' ').length >= 2) this.quiet();
      else return null;
    }
    return rest;
  }

  /** "kendini kapat": stop listening (the microphone closes) until the user turns it on again. */
  async goDeaf(stop = true): Promise<void> {
    // v1.2 "kapan": at once — the task stops, the microphone closes, the bar goes away
    if (this.busy && stop) this.stop();
    this.ask = null;
    this.confirm = null;
    this.ack++;
    const hide = host.native && this.settings['voice.deaf_hides'] !== false;
    if (hide) await window.__phaseExit?.('hide'); // (v1.5: the bar leaves folded, then the mic closes)
    else this.toast(this.wakeOn ? this.tr('deaf_wake', { name: this.wakeName }) : this.tr('deaf_on'), 'info');
    await this.stopHandsFree();
    if (this.mic !== 'off') await this.cancelMic();
  }

  // ── "Hey …" (v1.5) ──

  get wakeOn(): boolean { return this.settings['voice.wake'] === true && this.settings['voice.engine'] !== 'whisper'; }
  get wakeName(): string { return `Hey ${String(this.settings['voice.wake_name'] || 'phase')}`; }

  /** Follows `wakeWanted` (App.svelte): the recognizer runs for the name, or stops. */
  syncWake(want: boolean): void {
    if (want === this.standby) return;
    this.standby = want;
    if (want) this.send({ type: 'stt_start', lang: this.sttLang() });
    else if (!this.handsFree && !this.pttStt && this.mic === 'off' && this.teaching !== 'listen') this.send({ type: 'stt_stop' });
  }

  /** The words after "hey <name>" in what was heard (or in one of its other readings). */
  private calledIn(text: string, alts?: unknown): string | null {
    const name = String(this.settings['voice.wake_name'] || 'phase');
    const heard = Array.isArray(this.settings['voice.wake_heard']) ? this.settings['voice.wake_heard'].map(String) : [];
    for (const t of [text, ...(Array.isArray(alts) ? alts.map(String) : [])]) {
      const rest = called(t, name, heard);
      if (rest !== null) return rest;
    }
    return null;
  }

  /** Called by name: the bar comes up (without taking the focus) and listens. `rest`: what was
   *  said right after it is the first task. */
  private wake(rest: string, final: boolean): void {
    this.wokenHidden = this.hidden;
    this.wakeCut = !final;
    this.speechAt = performance.now();
    void this.startHandsFree();
    if (!this.handsFree) return;
    this.wokeAt = performance.now();
    this.hearing = !final;
    if (this.hidden) host.call('show');
    this.ack++;
    this.warm('wake');
    blip();
    if (final && rest) {
      this.sttBuf = [rest];
      this.sttMerge = window.setTimeout(() => this.flushStt(), soundsFinished(rest) ? 300 : 1300);
    }
  }

  /** Nobody said anything more: back to waiting for the name; a bar that was hidden hides again. */
  private async rest(): Promise<void> {
    // … unless the user is doing something in it
    if (this.wokenHidden && host.native && !this.menu && !this.draft.trim()) await window.__phaseExit?.('hide');
    await this.stopHandsFree();
  }

  /** Settings: "say it once" — how the recognizer writes the name is remembered. */
  teach(): void {
    if (this.teaching === 'listen') { this.endTeach(null); return; }
    if (this.handsFree) void this.stopHandsFree();
    this.teaching = 'listen';
    this.taughtAs = '';
    this.standby = false;
    this.send({ type: 'stt_start', lang: this.sttLang() });
    clearTimeout(this.teachTimer);
    this.teachTimer = window.setTimeout(() => this.endTeach('missed'), 14_000);
  }

  private taught(text: string, alts?: unknown): void {
    const all = [text, ...(Array.isArray(alts) ? alts.map(String) : [])].map(learned).filter(Boolean);
    if (!all.length) return; // a longer sentence: keep listening
    const old = Array.isArray(this.settings['voice.wake_heard']) ? this.settings['voice.wake_heard'].map(String) : [];
    this.setSetting('voice.wake_heard', [...new Set([...all, ...old])].slice(0, 10));
    this.taughtAs = text;
    this.endTeach('heard');
  }

  endTeach(to: null | 'heard' | 'missed'): void {
    clearTimeout(this.teachTimer);
    this.teaching = to;
    if (!this.handsFree) this.send({ type: 'stt_stop' });
  }

  /** A new name: the spellings learned for the old one go. */
  setWakeName(name: string): void {
    const n = name.trim().replace(/^hey\s+/i, '').slice(0, 24) || 'phase';
    this.settings = { ...this.settings, 'voice.wake_name': n, 'voice.wake_heard': [] };
    this.send({ type: 'settings', values: { 'voice.wake_name': n, 'voice.wake_heard': [] } });
    if (this.teaching !== 'listen') { this.teaching = null; this.taughtAs = ''; }
  }

  // ── screenshots (v1.5) ──

  takeShot(of: 'screen' | 'window' = 'screen'): void { this.send({ type: 'shot', of }); }
  openShot(what: 'file' | 'folder'): void { if (this.shot) this.send({ type: 'shot_open', id: this.shot.id, what }); }
  /** The preview stays while the pointer is on it. */
  keepShot(on: boolean): void {
    clearTimeout(this.shotTimer);
    if (!on) this.shotTimer = window.setTimeout(() => { this.shot = null; }, 9000);
  }

  /** v1.2 "tamamen kapan": quit phase. */
  quitApp(): void {
    if (this.busy) this.stop();
    void this.stopHandsFree();
    if (host.native) window.__phaseExit?.('quit');
    else this.toast(this.tr('deaf_on'), 'info');
  }

  /** The user is about to give a task: the agent process primes itself, the recognizer starts. */
  warm(why: string): void {
    const now = performance.now();
    if (now - this.lastWarm < 20_000) return;
    this.lastWarm = now;
    this.send({ type: 'warm', why });
    if (this.browserStt()) this.send({ type: 'stt_warm' });
  }

  private async hfPump(): Promise<void> {
    if (this.hfBusy) return;
    this.hfBusy = true;
    try {
      while (this.hfQueue.length && this.handsFree) {
        const wav = this.hfQueue.shift()!;
        this.thinking = true;
        const all = await this.transcribeWav(wav);
        const text = all ? this.notMine(all, true) : all;
        this.thinking = false;
        if (text && this.handsFree) this.onSpoken(text);
      }
    } finally {
      this.thinking = false;
      this.hfBusy = false;
    }
  }

  /** What to do with one spoken sentence (hands-free). */
  onSpoken(text: string): void {
    const n = normSpeech(text);
    if (!n || FILLERS.has(n)) return;
    const words = n.split(' ').length;
    if (this.confirm) {
      if (YES.has(n)) { this.replyConfirm(true); this.ack++; return; }
      if (NO.has(n)) { this.replyConfirm(false); this.ack++; return; }
    }
    if (wantsQuit(n)) { this.quitApp(); return; }
    const wish = speakWish(n);
    if (wish) { this.setSpeak(wish); this.ack++; return; }
    const first = this.ask || this.confirm ? '' : beforeDeaf(text);
    if (first) {
      // that first, then it closes
      this.onSpoken(first);
      if (this.busy) this.thenDeaf = true;
      return;
    }
    if (this.busy && deafLater(n)) { this.thenDeaf = true; this.ack++; return; }
    if (wantsDeaf(n)) { void this.goDeaf(); return; }
    if (this.ask) { this.answer(text); this.ack++; return; }
    if (isThanks(n)) { this.ack++; return; }
    if (this.busy) {
      if ((words <= 2 && STOP.has(n)) || wantsStop(n)) { this.stop(); this.ack++; return; }
      if (this.run === 'paused' && YES.has(n)) { this.submit(); return; }
      if (YES.has(n) || NO.has(n)) return;
      // "hadi", "kanka hızlı ol": keep working (a restart would only be slower)
      if (isPush(n)) { this.ack++; return; }
      // v1.5: said in one breath with the task that has just started: the rest of it, not an
      // interruption ("…cmd'yi açıp" + "Bilgisayarım'a gir")
      const last = this.lastSpoken;
      if (last && this.speechAt - last.at < 2600 && !corrects(n)) {
        this.ack++;
        this.runTask(`${last.text} ${text}`, true, true);
        return;
      }
      // v1.0: a new sentence while working goes to the agent with the running instruction as
      // context: a correction replaces it, a piece / a question joins it (v1.1)
      this.ack++;
      this.runTask(text, true);
      return;
    }
    if (YES.has(n) || NO.has(n) || STOP.has(n) || isNoise(n)) return; // a lone "tamam" / "dur" is not a task
    // v1.9: said to somebody else. Said again, it was meant for phase after all.
    if (isTalk(n) && !(this.lastTalk.n === n && performance.now() - this.lastTalk.at < 30_000)) {
      this.lastTalk = { n, at: performance.now() };
      this.send({ type: 'spoken', note: `not for phase, it asks for nothing (${words} words)` });
      return;
    }
    this.ack++;
    this.runTask(text, true);
  }

  setSpeak(to: 'on' | 'off'): void {
    if (to === 'off') this.quiet();
    this.setSetting('voice.speak', to === 'off' ? 'off' : this.speakHow === 'off' ? 'natural' : this.speakHow);
    this.toast(this.tr(to === 'on' ? 'sp_on' : 'sp_off'), 'ok');
  }

  installVoice(): void {
    this.voiceCard = true;
    this.voice = { ...this.voice, state: 'downloading', pct: 0 };
    this.send({ type: 'voice_install' });
  }

  cancelVoice(): void {
    this.send({ type: 'voice_cancel' });
  }

  removeVoice(): void {
    this.send({ type: 'voice_remove' });
  }

  // ───────────────────────── tests ─────────────────────────

  snapshot(): Ev {
    return {
      run: this.run, mic: this.mic, handsFree: this.handsFree, hearing: this.hearing, thinking: this.thinking, sttMode: this.sttMode, menu: this.menu, panel: this.panel, title: this.title, steps: this.steps.length,
      speaking: this.speaking, standby: this.standby, teaching: this.teaching, shot: this.shot?.name ?? null,
      confirm: !!this.confirm, ask: !!this.ask, result: this.result?.status ?? null, voiceCard: this.voiceCard,
      voice: this.voice.state, connect: this.connect, lang: this.lang, dot: this.dot, logo: this.logo, draft: this.draft,
      settingsTab: this.settingsTab, models: Object.fromEntries(Object.entries(this.models).map(([k, v]) => [k, { n: v.list.length, selected: v.selected, loading: v.loading }])),
      usage: Object.fromEntries(Object.entries(this.usage).map(([k, v]) => [k, { n: v.items.length, loading: v.loading, note: !!v.note }])),
    };
  }
}

export const S = new Store();
export { host };
