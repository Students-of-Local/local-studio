import { join } from "node:path";
import * as Effect from "effect/Effect";
import * as Schema from "effect/Schema";
import { type LocalControllerLink, type LocalEndpoint, LocalNode, LocalUsage } from "./contracts.ts";
import { type Config, fetchJson, home, now, readJson, writeJson } from "./core.ts";
import { MISSES } from "./discovery.ts";

const MAX_DEPTH = 4;
const MAX_NODES = 32;
const FRESH_MS = 5_000;

export const normUrl = (u: string): string => u.trim().replace(/\/+$/, "");

const isLoopback = (u: string): boolean => /^https?:\/\/(localhost|127\.[\d.]+|\[::1\])(:|$)/.test(u);

export const accessHeaders = (config: Config, url: string): Record<string, string> => {
  const access = Object.entries(config.access ?? {}).find(([peer]) => normUrl(peer) === url)?.[1];
  return access ? { "CF-Access-Client-Id": access.id, "CF-Access-Client-Secret": access.secret } : {};
};

export interface Graph {
  links: LocalControllerLink[];
  nodes: { url: string; depth: number; node: LocalNode }[];
}

const usagePath = join(home, "usage.json");
const { model: _model, ...usageFields } = LocalUsage.fields;

export const saveJson = (path: string, value: unknown, label: string): void => {
  try {
    writeJson(path, value);
  } catch (error) {
    console.error(`${label} persistence failed`, String(error));
  }
};

export const makeUsage = () => {
  const counts = new Map(Object.entries(readJson(usagePath, Schema.Record(Schema.String, Schema.Struct(usageFields)), {})));
  return {
    record: (model: string, tokens: number | null = null) => {
      const c: Omit<LocalUsage, "model"> = counts.get(model) ?? { requests: 0, lastAt: null };
      const lastAt = now();
      const day = lastAt.slice(0, 10);
      counts.set(model, { requests: c.requests + 1, lastAt,
        measuredRequests: (c.measuredRequests ?? 0) + Number(tokens !== null),
        tokens: { ...c.tokens, ...(tokens === null ? {} : { [day]: (c.tokens?.[day] ?? 0) + tokens }) },
      });
      saveJson(usagePath, Object.fromEntries(counts), "Usage");
    },
    list: (): LocalUsage[] => [...counts].map(([model, c]) => ({ model, ...c })).sort((a, b) => b.requests - a.requests || a.model.localeCompare(b.model)),
  };
};

export const makeGraph = (config: () => Config, self: () => LocalNode) => {
  let last: { at: number; graph: Graph } | null = null;
  let walking: Promise<Graph> | null = null;
  const seen = new Map<string, { node: LocalNode; at: string; misses: number; down: boolean }>();

  const heard = (url: string, answered: boolean) => {
    const peer = seen.get(url);
    if (peer) seen.set(url, { ...peer, at: answered ? now() : peer.at, down: !answered });
  };

  const fetchNode = (url: string) =>
    fetchJson(`${url}/api/node`, 8_000, { authorization: `Bearer ${config().fleetKey}`, ...accessHeaders(config(), url) }).pipe(
      Effect.flatMap((r) =>
        r.status !== 200 ? Effect.fail(`HTTP ${r.status}`) : Schema.decodeUnknownEffect(LocalNode)(r.body).pipe(Effect.mapError(() => "not a Local Studio controller")),
      ),
      Effect.result,
    );

  const walk = Effect.gen(function* () {
    const me = self();
    const ids = new Set([me.controller.id]);
    const urls = new Set([normUrl(me.controller.url)]);
    const links: LocalControllerLink[] = [{ ...me.controller, self: true, reachable: true, error: null, usage: me.usage }];
    const nodes: Graph["nodes"] = [];
    let frontier = config().peers.map(normUrl);
    for (let depth = 1; depth <= MAX_DEPTH && frontier.length && nodes.length < MAX_NODES; depth++) {
      const batch = [...new Set(frontier)].filter((u) => !urls.has(u)).slice(0, MAX_NODES - nodes.length);
      for (const u of batch) urls.add(u);
      const got = yield* Effect.forEach(batch, (u) => fetchNode(u).pipe(Effect.map((r) => [u, r, now()] as const)), { concurrency: 8 });
      frontier = [];
      for (const [url, r, at] of got) {
        const prev = seen.get(url);
        let found: { node: LocalNode; at: string; error: string | null };
        if (r._tag === "Failure") {
          if (!prev) {
            links.push({ id: null, name: null, url, self: false, reachable: false, error: r.failure, seenAt: null });
            continue;
          }
          const misses = prev.misses + 1;
          seen.set(url, { ...prev, misses });
          if (misses >= MISSES) {
            links.push({ id: prev.node.controller.id, name: prev.node.controller.name, url, self: false, reachable: false, error: r.failure, seenAt: prev.at });
            continue;
          }
          found = { node: prev.node, at: prev.at, error: r.failure };
        } else {
          found = { node: r.success, at, error: null };
          seen.set(url, { node: found.node, at: found.at, misses: 0, down: false });
        }
        const n = found.node;
        if (ids.has(n.controller.id)) continue;
        ids.add(n.controller.id);
        nodes.push({ url, depth, node: n });
        links.push({ id: n.controller.id, name: n.controller.name, url, self: false, reachable: true, error: found.error, seenAt: found.at, usage: n.usage });
        frontier.push(...n.peers.map(normUrl).filter((p) => isLoopback(url) || !isLoopback(p)));
      }
    }
    return { links, nodes };
  });

  const refresh = (): Promise<Graph> => {
    const at = Date.now();
    const current = Effect.runPromise(walk).then((graph) => {
      if (walking === current) {
        last = { at, graph };
        walking = null;
      }
      return graph;
    });
    return current;
  };

  return {
    get: async (): Promise<Graph> => {
      if (last && Date.now() - last.at < FRESH_MS) return last.graph;
      walking ??= refresh();
      return last?.graph ?? walking;
    },
    invalidate: () => {
      last = null;
      walking = null;
    },
    heard,
    down: (url: string): boolean => seen.get(url)?.down === true,
    alive: async (url: string): Promise<boolean> => {
      const peer = seen.get(url);
      if (peer && !peer.down && Date.now() - Date.parse(peer.at) < FRESH_MS) return true;
      const health = await Effect.runPromise(Effect.result(fetchJson(`${url}/api/health`, 1_500, accessHeaders(config(), url))));
      const answered = health._tag === "Success" && health.success.status === 200;
      heard(url, answered);
      return answered;
    },
  };
};

export interface Route {
  endpoint: LocalEndpoint;
  base: string;
  peer: string | null;
  depth: number;
}

export const liveModels = (local: (LocalEndpoint & { base: string })[], g: Graph): Map<string, Route[]> => {
  const out = new Map<string, Route[]>();
  const add = (ep: LocalEndpoint, base: string, peer: string | null, depth: number) => {
    if (ep.live) for (const m of ep.models) out.set(m, [...(out.get(m) ?? []), { endpoint: ep, base, peer, depth }]);
  };
  for (const ep of local) add(ep, ep.base, null, 0);
  for (const n of g.nodes) for (const ep of n.node.endpoints) add(ep, n.url, n.url, n.depth);
  return out;
};

export const graphUsage = (local: LocalUsage[], g: Graph): Map<string, LocalUsage> => {
  const total = new Map<string, Required<LocalUsage>>();
  for (const u of [local, ...g.nodes.map((n) => n.node.usage)].flat()) {
    const previous: Required<LocalUsage> = total.get(u.model) ?? { model: u.model, requests: 0, lastAt: null, measuredRequests: 0, tokens: {} };
    const tokens = { ...previous.tokens };
    for (const [day, count] of Object.entries(u.tokens ?? {})) tokens[day] = (tokens[day] ?? 0) + count;
    total.set(u.model, { model: u.model, requests: previous.requests + u.requests,
      lastAt: [previous.lastAt, u.lastAt].filter((at): at is string => !!at).sort().at(-1) ?? null,
      measuredRequests: previous.measuredRequests + (u.measuredRequests ?? 0), tokens,
    });
  }
  return total;
};

export const pickAuto = (live: Map<string, Route[]>, usage: Map<string, LocalUsage>): string | null =>
  [...live.keys()].filter((m) => m !== "auto").sort((a, b) => (usage.get(b)?.requests ?? 0) - (usage.get(a)?.requests ?? 0) || a.localeCompare(b))[0] ?? null;
