// Microphone → 16 kHz mono PCM16 WAV, with a live level for the logo meter.
// getUserMedia + an AudioWorklet (loaded from a Blob URL: the page is one self-contained file).

const WORKLET = `
class PhaseRec extends AudioWorkletProcessor {
  constructor() { super(); this.n = 0; this.acc = 0; this.peak = 0; }
  process(inputs) {
    const ch = inputs[0] && inputs[0][0];
    if (ch && ch.length) {
      this.port.postMessage(ch.slice(0));
      for (let i = 0; i < ch.length; i++) { const v = ch[i]; this.acc += v * v; const a = Math.abs(v); if (a > this.peak) this.peak = a; }
      this.n += ch.length;
      if (this.n >= sampleRate / 30) {
        this.port.postMessage({ rms: Math.sqrt(this.acc / this.n), peak: this.peak });
        this.n = 0; this.acc = 0; this.peak = 0;
      }
    }
    return true;
  }
}
registerProcessor('phase-rec', PhaseRec);
`;

export type MicError = 'denied' | 'missing' | 'failed';

export class Recorder {
  private ctx: AudioContext | null = null;
  private stream: MediaStream | null = null;
  private node: AudioWorkletNode | null = null;
  private chunks: Float32Array[] = [];
  rate = 16000;
  onLevel: (level: number) => void = () => {};
  /** Continuous mode: every audio block goes here instead of being kept for stop(). */
  onChunk: ((block: Float32Array) => void) | null = null;

  get active(): boolean {
    return !!this.ctx;
  }

  private gen = 0;

  async start(): Promise<void> {
    if (this.ctx) return;
    const my = ++this.gen;
    // cancel()/stop() while the microphone is still opening must not leave it open
    const cancelled = () => my !== this.gen;
    const bail = async (stream: MediaStream | null, ctx: AudioContext | null) => {
      stream?.getTracks().forEach(t => t.stop());
      try { await ctx?.close(); } catch { /* */ }
      throw Object.assign(new Error('cancelled'), { code: 'cancelled' });
    };
    if (!navigator.mediaDevices?.getUserMedia) throw Object.assign(new Error('no getUserMedia'), { code: 'missing' as MicError });
    let stream: MediaStream;
    try {
      stream = await navigator.mediaDevices.getUserMedia({
        audio: { channelCount: 1, echoCancellation: true, noiseSuppression: true, autoGainControl: true },
      });
      if (cancelled()) return bail(stream, null);
      this.stream = stream;
    } catch (e) {
      if ((e as { code?: string }).code === 'cancelled') throw e;
      const name = (e as DOMException)?.name || '';
      const code: MicError = name === 'NotAllowedError' || name === 'SecurityError' ? 'denied' : name === 'NotFoundError' || name === 'OverconstrainedError' ? 'missing' : 'failed';
      throw Object.assign(new Error(name || 'mic'), { code });
    }
    // Chromium resamples the input for a 16 kHz context
    let ctx: AudioContext;
    try {
      ctx = new AudioContext({ sampleRate: 16000, latencyHint: 'interactive' });
    } catch {
      ctx = new AudioContext();
    }
    this.ctx = ctx;
    this.rate = ctx.sampleRate;
    const url = URL.createObjectURL(new Blob([WORKLET], { type: 'application/javascript' }));
    try {
      await ctx.audioWorklet.addModule(url);
    } catch (e) {
      if (cancelled()) return bail(stream, ctx);
      throw e;
    } finally {
      URL.revokeObjectURL(url);
    }
    if (cancelled()) return bail(stream, ctx);
    const src = ctx.createMediaStreamSource(stream);
    const node = new AudioWorkletNode(ctx, 'phase-rec', { numberOfInputs: 1, numberOfOutputs: 0, channelCount: 1 });
    node.port.onmessage = (m: MessageEvent) => {
      const d = m.data;
      if (d instanceof Float32Array) {
        if (this.onChunk) this.onChunk(d);
        else this.chunks.push(d);
      }
      else if (d && typeof d.rms === 'number') {
        // speech sits around −40…−10 dBFS: map to 0..1 with a soft curve
        const db = 20 * Math.log10(Math.max(1e-5, d.rms));
        this.onLevel(Math.max(0, Math.min(1, (db + 52) / 40)));
      }
    };
    src.connect(node);
    this.node = node;
    if (ctx.state === 'suspended') await ctx.resume();
  }

  /** Stop and return the WAV (null when nothing was recorded). */
  async stop(): Promise<{ wav: Blob; seconds: number } | null> {
    const chunks = this.chunks;
    const rate = this.rate;
    await this.close();
    const n = chunks.reduce((a, c) => a + c.length, 0);
    if (n < rate * 0.25) return null;
    const pcm = new Float32Array(n);
    let o = 0;
    for (const c of chunks) {
      pcm.set(c, o);
      o += c.length;
    }
    const mono16k = rate === 16000 ? pcm : resample(pcm, rate, 16000);
    return { wav: encodeWav(mono16k, 16000), seconds: n / rate };
  }

  async cancel(): Promise<void> {
    await this.close();
  }

  private async close(): Promise<void> {
    this.gen++;
    this.chunks = [];
    try {
      this.node?.port.close();
      this.node?.disconnect();
    } catch { /* */ }
    this.stream?.getTracks().forEach(t => t.stop());
    const ctx = this.ctx;
    this.ctx = null;
    this.node = null;
    this.stream = null;
    this.onLevel(0);
    try {
      await ctx?.close();
    } catch { /* */ }
  }
}

// ───────────────────────── voice activity detection ─────────────────────────
// Hands-free listening: an energy detector with an adaptive noise floor cuts the microphone stream
// into utterances. Speech starts when most of the last 160 ms are clearly above the floor; it ends
// after ~0.75 s below it. Short blips (a cough, a click) are dropped; a pre-roll keeps the first
// syllable. Pure logic (no Web Audio) so it can be tested with synthetic signals.

export interface VadOptions {
  frameMs: number; // analysis frame
  onsetDb: number; // speech: this far above the noise floor…
  absOnsetDb: number; // …and at least this loud (dBFS)
  keepDb: number; // still speech while this far above the floor
  onsetFrames: number; // of the last `onsetWindow` frames, this many must be loud
  onsetWindow: number;
  minSpeechMs: number; // shorter utterances are noise
  hangMs: number; // silence that ends an utterance
  prerollMs: number; // audio kept before the onset
  tailMs: number; // audio kept after the last loud frame
  maxMs: number; // an utterance never runs longer (it is cut and the rest continues)
}

export const VAD_DEFAULTS: VadOptions = {
  frameMs: 20, onsetDb: 11, absOnsetDb: -50, keepDb: 6.5, onsetFrames: 5, onsetWindow: 8,
  minSpeechMs: 320, hangMs: 750, prerollMs: 420, tailMs: 180, maxMs: 14000,
};

export class Segmenter {
  state: 'quiet' | 'speech' = 'quiet';
  floor = -60;
  onStart: () => void = () => {};
  onUtterance: (pcm: Float32Array, rate: number) => void = () => {};
  onDrop: (ms: number) => void = () => {};
  readonly o: VadOptions;
  private n: number; // samples per frame
  private cur: Float32Array;
  private fill = 0;
  private recent: boolean[] = []; // loud flags of the last frames
  private pre: Float32Array[] = []; // quiet frames (pre-roll)
  private utt: Float32Array[] = []; // frames of the current utterance
  private loudFrames = 0;
  private sinceLoud = 0;
  private warm = 0; // frames seen (the floor settles during the first ~300 ms)

  constructor(readonly rate: number, opts: Partial<VadOptions> = {}) {
    this.o = { ...VAD_DEFAULTS, ...opts };
    this.n = Math.max(32, Math.round((rate * this.o.frameMs) / 1000));
    this.cur = new Float32Array(this.n);
  }

  private frames(ms: number): number {
    return Math.max(1, Math.round(ms / this.o.frameMs));
  }

  push(block: Float32Array): void {
    let i = 0;
    while (i < block.length) {
      const k = Math.min(this.n - this.fill, block.length - i);
      this.cur.set(block.subarray(i, i + k), this.fill);
      this.fill += k;
      i += k;
      if (this.fill === this.n) {
        this.frame(this.cur);
        this.cur = new Float32Array(this.n);
        this.fill = 0;
      }
    }
  }

  /** Force the end (e.g. listening stopped while someone was talking). */
  flush(): void {
    if (this.state === 'speech') this.finish();
  }

  private frame(f: Float32Array): void {
    let acc = 0;
    for (let i = 0; i < f.length; i++) acc += f[i] * f[i];
    const db = 10 * Math.log10(acc / f.length + 1e-12);
    this.warm++;
    const o = this.o;
    const loud = db > Math.max(this.floor + o.onsetDb, o.absOnsetDb);
    const keep = db > Math.max(this.floor + o.keepDb, o.absOnsetDb - 5);
    if (this.state === 'quiet') {
      // the floor follows the room: falls fast, rises slowly (speech must not lift it)
      const a = db < this.floor ? 0.3 : this.warm < 15 ? 0.2 : 0.012;
      this.floor = Math.min(-30, Math.max(-85, this.floor + a * (db - this.floor)));
      this.pre.push(f);
      if (this.pre.length > this.frames(o.prerollMs) + o.onsetWindow) this.pre.shift();
      this.recent.push(loud);
      if (this.recent.length > o.onsetWindow) this.recent.shift();
      if (this.warm > 10 && this.recent.filter(Boolean).length >= o.onsetFrames) {
        this.state = 'speech';
        this.utt = this.pre;
        this.pre = [];
        this.loudFrames = this.recent.filter(Boolean).length;
        this.sinceLoud = 0;
        this.recent = [];
        this.onStart();
      }
      return;
    }
    this.utt.push(f);
    if (loud) this.loudFrames++;
    this.sinceLoud = keep ? 0 : this.sinceLoud + 1;
    if (this.sinceLoud >= this.frames(o.hangMs)) this.finish();
    else if (this.utt.length * o.frameMs >= o.maxMs) this.emit(this.utt, true);
  }

  private finish(): void {
    const tail = this.frames(this.o.tailMs);
    const keepN = Math.max(0, this.utt.length - Math.max(0, this.sinceLoud - tail));
    this.emit(this.utt.slice(0, keepN), false);
    this.state = 'quiet';
    this.recent = [];
    this.pre = this.utt.slice(-4); // a little context for a quick follow-up
    this.utt = [];
  }

  private emit(frames: Float32Array[], cont: boolean): void {
    const speechMs = this.loudFrames * this.o.frameMs;
    if (speechMs >= this.o.minSpeechMs && frames.length) {
      const pcm = new Float32Array(frames.length * this.n);
      frames.forEach((fr, i) => pcm.set(fr, i * this.n));
      this.onUtterance(pcm, this.rate);
    } else {
      this.onDrop(speechMs);
    }
    if (cont) {
      // 14 s without a pause is rarely one command: probably a steady noise — get less sensitive
      this.utt = [];
      this.loudFrames = 0;
      this.floor = Math.min(-30, this.floor + 6);
    }
  }
}

/** 16 kHz mono WAV of an utterance. */
export function utteranceWav(pcm: Float32Array, rate: number): Blob {
  return encodeWav(rate === 16000 ? pcm : resample(pcm, rate, 16000), 16000);
}

export function resample(x: Float32Array, from: number, to: number): Float32Array {
  if (from === to) return x;
  const ratio = from / to;
  const n = Math.floor(x.length / ratio);
  const out = new Float32Array(n);
  for (let i = 0; i < n; i++) {
    // average over the source window (cheap low-pass) for downsampling
    const a = i * ratio, b = Math.min(x.length, (i + 1) * ratio);
    let s = 0, k = 0;
    for (let j = Math.floor(a); j < b; j++) { s += x[j]; k++; }
    out[i] = k ? s / k : 0;
  }
  return out;
}

export function encodeWav(pcm: Float32Array, rate: number): Blob {
  const buf = new ArrayBuffer(44 + pcm.length * 2);
  const v = new DataView(buf);
  const str = (o: number, s: string) => { for (let i = 0; i < s.length; i++) v.setUint8(o + i, s.charCodeAt(i)); };
  str(0, 'RIFF'); v.setUint32(4, 36 + pcm.length * 2, true); str(8, 'WAVE');
  str(12, 'fmt '); v.setUint32(16, 16, true); v.setUint16(20, 1, true); v.setUint16(22, 1, true);
  v.setUint32(24, rate, true); v.setUint32(28, rate * 2, true); v.setUint16(32, 2, true); v.setUint16(34, 16, true);
  str(36, 'data'); v.setUint32(40, pcm.length * 2, true);
  for (let i = 0; i < pcm.length; i++) {
    const s = Math.max(-1, Math.min(1, pcm[i]));
    v.setInt16(44 + i * 2, s < 0 ? s * 0x8000 : s * 0x7fff, true);
  }
  return new Blob([buf], { type: 'audio/wav' });
}

export async function transcribe(wav: Blob, token: string): Promise<{ text?: string; error?: string; message?: string }> {
  const r = await fetch(`/voice?t=${encodeURIComponent(token)}`, { method: 'POST', body: wav, headers: { 'Content-Type': 'audio/wav' } });
  try {
    return await r.json();
  } catch {
    return { error: 'voice_failed', message: `HTTP ${r.status}` };
  }
}
