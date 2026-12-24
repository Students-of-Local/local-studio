import { freemem, totalmem } from "node:os";
import { join } from "node:path";
import * as Effect from "effect/Effect";
import * as Schema from "effect/Schema";
import type { LocalJob, LocalTelemetry } from "./contracts.ts";
import { exec, home, now, readJson } from "./core.ts";
import { bearer, type Endpoint, engineKey } from "./discovery.ts";
import { saveJson } from "./graph.ts";
import type { RawGpu } from "./hardware.ts";

const MINUTE = 60_000;
const DAY_LIMIT = 800;
const BUCKET_MINUTES = 5;
const BUCKETS = (24 * 60) / BUCKET_MINUTES;
const RATE_WINDOW_MS = 16_000;
const TTFT_WINDOW = 60;
const KEEP_MS = 24 * 60 * MINUTE;
const storePath = join(home, "telemetry.json");

type Kind = "vllm" | "sglang" | "llamacpp";

const NAMES = {
  generation: ["vllm:generation_tokens_total", "sglang:generation_tokens_total", "llamacpp:tokens_predicted_total"],
  prompt: ["vllm:prompt_tokens_total", "sglang:prompt_tokens_total", "llamacpp:prompt_tokens_total"],
  ttftSum: ["vllm:time_to_first_token_seconds_sum", "sglang:time_to_first_token_seconds_sum"],
  ttftCount: ["vllm:time_to_first_token_seconds_count", "sglang:time_to_first_token_seconds_count"],
  running: ["vllm:num_requests_running", "sglang:num_running_reqs", "llamacpp:requests_processing"],
  waiting: ["vllm:num_requests_waiting", "sglang:num_queue_reqs", "llamacpp:requests_deferred"],
  kv: ["vllm:kv_cache_usage_perc", "vllm:gpu_cache_usage_perc", "sglang:token_usage", "llamacpp:kv_cache_usage_ratio"],
} as const;

const Counters = Schema.Struct({ generation: Schema.Number, prompt: Schema.Number, ttftSum: Schema.Number, ttftCount: Schema.Number });
type Counters = typeof Counters.Type;
const Minute = Schema.Struct({ ...Counters.fields, t: Schema.Number, running: Schema.Number, kv: Schema.Number });
type Minute = { -readonly [K in keyof typeof Minute.Type]: (typeof Minute.Type)[K] };
const Store = Schema.Struct({
  minutes: Schema.Array(Minute),
  days: Schema.Record(Schema.String, Schema.Tuple([Schema.Number, Schema.Number])),
  counters: Schema.Record(Schema.String, Counters),
});

interface Reading {
  kind: Kind | null;
  counters: Counters | null;
  running: number | null;
  waiting: number | null;
  kv: number | null;
}

export const parseMetrics = (text: string): Map<string, number> => {
  const out = new Map<string, number>();
  for (const line of text.split("\n")) {
    const [, name, raw] = /^([A-Za-z_:][\w:]*)(?:\{.*\})?\s+(\S+)/.exec(line) ?? [];
    const value = Number(raw);
    if (name && Number.isFinite(value)) out.set(name, (out.get(name) ?? 0) + value);
  }
  return out;
};

const pick = (m: Map<string, number>, names: readonly string[]): number | null =>
  names.map((n) => m.get(n)).find((v) => v !== undefined) ?? null;

const reading = (m: Map<string, number>): Reading => {
  const name = NAMES.generation.find((n) => m.has(n));
  const kv = pick(m, NAMES.kv);
  const count = (names: readonly string[]) => pick(m, names) ?? 0;
  const engine = name
    ? { kind: name.split(":")[0] as Kind, counters: { generation: count(NAMES.generation), prompt: count(NAMES.prompt), ttftSum: count(NAMES.ttftSum), ttftCount: count(NAMES.ttftCount) } }
    : { kind: null, counters: null };
  return {
    ...engine,
    running: pick(m, NAMES.running),
    waiting: pick(m, NAMES.waiting),
    kv: kv === null ? null : kv * 100,
  };
};

const delta = (cur: number, prev: number): number => (cur >= prev ? cur - prev : cur);

const add = (a: number, b: number): number => a + b;

const fold = (values: readonly (number | null)[], f: (a: number, b: number) => number, start: number): number | null =>
  values.reduce<number | null>((s, v) => (v === null ? s : f(s ?? start, v)), null);

const elapsedSeconds = (s: string): number | null => {
  const m = /^(?:(\d+)-)?(?:(\d+):)?(\d+):(\d+)$/.exec(s.trim());
  return m ? ((Number(m[1] ?? 0) * 24 + Number(m[2] ?? 0)) * 60 + Number(m[3])) * 60 + Number(m[4]) : null;
};

const scrape = (ep: Endpoint, key: string | undefined) =>
  Effect.tryPromise(async () => {
    const r = await fetch(`${ep.base}/metrics`, { headers: bearer(key), signal: AbortSignal.timeout(2_500), redirect: "manual" });
    return r.ok ? reading(parseMetrics(await r.text())) : null;
  }).pipe(Effect.orElseSucceed(() => null));

export const makeTelemetry = () => {
  const stored = readJson(storePath, Store, { minutes: [], days: {}, counters: {} });
  const minutes: Minute[] = stored.minutes.map((m) => ({ ...m }));
  const days = new Map<string, [number, number]>(Object.entries(stored.days).map(([d, v]) => [d, [v[0], v[1]]]));
  const counters = new Map<string, Counters>(Object.entries(stored.counters));
  const sortedDays = () => [...days].sort(([a], [b]) => a.localeCompare(b));
  let recent = new Map<string, { at: number; generation: number }[]>();
  const started = Date.now();
  const sampled = new Map<string, number>();
  const loaded = new Map<string, string | null>();
  let current: Minute | null = null;
  let live: { engines: { ep: Endpoint; reading: Reading | null }[]; decode: number | null } = { engines: [], decode: null };

  const persist = () => saveJson(storePath, { minutes, days: Object.fromEntries(sortedDays().slice(-DAY_LIMIT)), counters: Object.fromEntries(counters) }, "Telemetry");

  const roll = (at: number) => {
    const t = Math.floor(at / MINUTE) * MINUTE;
    if (current) {
      if (current.t === t) return current;
      minutes.push(current);
      while ((minutes[0]?.t ?? Infinity) <= t - 24 * 60 * MINUTE) minutes.shift();
      persist();
    }
    current = { t, generation: 0, prompt: 0, ttftSum: 0, ttftCount: 0, running: 0, kv: 0 };
    return current;
  };

  const loadedAt = (ep: Endpoint, jobs: readonly LocalJob[]) =>
    Effect.gen(function* () {
      const key = engineKey(ep);
      const job = jobs.find((j) => j.id === ep.jobId);
      if (job) return job.startedAt;
      const cached = loaded.get(key);
      if (cached !== undefined) return cached;
      const seconds = ep.pid ? elapsedSeconds((yield* exec(["ps", "-o", "etime=", "-p", String(ep.pid)], 3_000)).stdout) : null;
      const at = seconds === null ? null : new Date(Date.now() - seconds * 1000).toISOString();
      loaded.set(key, at);
      return at;
    });

  const sample = (endpoints: readonly Endpoint[], keys: Record<string, string>) =>
    Effect.gen(function* () {
      const eps = endpoints.filter((e) => e.live);
      const engines = yield* Effect.forEach(eps, (ep) => Effect.map(scrape(ep, keys[String(ep.port)]), (r) => ({ ep, reading: r })), { concurrency: 8 });
      const at = Date.now();
      const minute = roll(at);
      const day = new Date(at).toISOString().slice(0, 10);
      let decode: number | null = null;
      let running = 0;
      const next: typeof recent = new Map();
      for (const { ep, reading: r } of engines) {
        if (!r) continue;
        minute.kv = Math.max(minute.kv, r.kv ?? 0);
        running += r.running ?? 0;
        if (!r.counters) continue;
        const key = engineKey(ep);
        const prev = counters.get(key);
        const watched = at - (sampled.get(key) ?? 0) <= BUCKET_MINUTES * MINUTE;
        counters.set(key, r.counters);
        sampled.set(key, at);
        if (prev) {
          const d = {
            generation: delta(r.counters.generation, prev.generation),
            prompt: delta(r.counters.prompt, prev.prompt),
            ttftSum: delta(r.counters.ttftSum, prev.ttftSum),
            ttftCount: delta(r.counters.ttftCount, prev.ttftCount),
          };
          if (watched) {
            minute.generation += d.generation;
            minute.prompt += d.prompt;
            minute.ttftSum += d.ttftSum;
            minute.ttftCount += d.ttftCount;
          }
          const today = days.get(day) ?? [0, 0];
          days.set(day, [today[0] + d.prompt, today[1] + d.generation]);
        }
        const history = [...(recent.get(key) ?? []), { at, generation: r.counters.generation }].filter((s) => at - s.at <= RATE_WINDOW_MS);
        next.set(key, history);
        const first = history[0]!;
        decode = (decode ?? 0) + (at > first.at && r.counters.generation >= first.generation ? ((r.counters.generation - first.generation) * 1000) / (at - first.at) : 0);
      }
      minute.running = Math.max(minute.running, running);
      for (const key of counters.keys())
        if (at - (sampled.get(key) ?? started) > KEEP_MS) {
          counters.delete(key);
          sampled.delete(key);
        }
      recent = next;
      live = { engines, decode };
    });

  const view = (gpus: readonly RawGpu[], jobs: readonly LocalJob[], history: boolean) =>
    Effect.gen(function* () {
      const at = Date.now();
      const window = [...minutes.filter((m) => m.t > at - 24 * 60 * MINUTE), ...(current ? [current] : [])];
      const readings = live.engines.map((e) => e.reading).filter((r): r is Reading => r !== null);
      const sum = (f: (r: Reading) => number | null) => fold(readings.map(f), add, 0);
      const kvNow = fold(readings.map((r) => r.kv), Math.max, 0);
      const ttft = (ms: Minute[]) => {
        const count = ms.reduce((s, m) => s + m.ttftCount, 0);
        return count > 0 ? (ms.reduce((s, m) => s + m.ttftSum, 0) / count) * 1000 : null;
      };
      const best = fold(window.map((m) => ttft([m])), Math.min, Infinity);
      const peak = (f: (m: Minute) => number) => (readings.length > 0 ? Math.max(0, ...window.map(f)) : null);
      const engines = yield* Effect.forEach(live.engines, ({ ep, reading: r }) =>
        Effect.map(loadedAt(ep, jobs), (loadedAt) => ({ port: ep.port, models: [...ep.models], kind: r?.kind ?? null, loadedAt })),
      );
      const out: LocalTelemetry = {
        generatedAt: now(),
        engines,
        live: {
          decodeTps: live.decode,
          running: sum((r) => r.running),
          waiting: sum((r) => r.waiting),
          kvPercent: kvNow,
          ttftMs: ttft(window.filter((m) => m.t > at - TTFT_WINDOW * MINUTE)) ?? ttft(window),
        },
        peaks: {
          running: peak((m) => m.running),
          kvPercent: peak((m) => m.kv),
          ttftBestMs: best,
        },
        gpus: gpus.map(({ uuid: _uuid, busy: _busy, ...g }) => g),
        memory: { totalBytes: totalmem(), freeBytes: freemem() },
      };
      if (!history) return out;
      const step = BUCKET_MINUTES * MINUTE;
      const end = Math.floor(at / step) * step + step;
      const start = end - BUCKETS * step;
      const values = Array.from({ length: BUCKETS }, () => 0);
      for (const m of window) {
        const i = Math.floor((m.t - start) / step);
        const v = values[i];
        if (v !== undefined) values[i] = v + m.generation / (step / 1000);
      }
      return {
        ...out,
        history: {
          decode: { start: new Date(start).toISOString(), stepSeconds: step / 1000, values },
          days: sortedDays().map(([day, [prompt, generation]]) => ({ day, prompt, generation })),
        },
      };
    });

  const running = (ep: Endpoint): number | null => live.engines.find((e) => engineKey(e.ep) === engineKey(ep))?.reading?.running ?? null;

  return { sample, view, running };
};
