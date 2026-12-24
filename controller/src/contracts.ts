import * as Effect from "effect/Effect";
import * as Schema from "effect/Schema";

export const LOCAL_STUDIO_CONTROLLER_HEADER = "x-local-studio-controller";

const OptionalString = Schema.NullOr(Schema.String);
const OptionalNumber = Schema.NullOr(Schema.Number);

export const LocalGpuTelemetry = Schema.Struct({
  index: Schema.Number,
  name: Schema.String,
  memoryUsedMiB: Schema.Number,
  memoryTotalMiB: Schema.Number,
  powerW: OptionalNumber,
  powerLimitW: OptionalNumber,
  temperatureC: OptionalNumber,
  utilization: OptionalNumber,
});
export type LocalGpuTelemetry = typeof LocalGpuTelemetry.Type;

export const LocalGpu = Schema.Struct({ ...LocalGpuTelemetry.fields, card: OptionalString, busy: Schema.Boolean });
export type LocalGpu = typeof LocalGpu.Type;

export const LocalHardware = Schema.Struct({
  cpus: Schema.Number,
  memTotalBytes: Schema.Number,
  memFreeBytes: Schema.Number,
  gpus: Schema.Array(LocalGpu),
});
export type LocalHardware = typeof LocalHardware.Type;

export const LocalEndpoint = Schema.Struct({
  id: Schema.String,
  controllerId: Schema.String,
  port: Schema.Number,
  pid: Schema.NullOr(Schema.Number),
  models: Schema.Array(Schema.String),
  live: Schema.Boolean,
  lastSeenAt: OptionalString,
  jobId: OptionalString,
  state: Schema.optionalKey(Schema.Literals(["loaded", "empty", "unreachable"])),
  checkedAt: Schema.optionalKey(OptionalString),
  failures: Schema.optionalKey(Schema.Number),
  error: Schema.optionalKey(OptionalString),
  latencyMs: Schema.optionalKey(OptionalNumber),
  running: Schema.optionalKey(OptionalNumber),
});
export type LocalEndpoint = typeof LocalEndpoint.Type;

export const LocalUsage = Schema.Struct({
  model: Schema.String,
  requests: Schema.Number,
  lastAt: OptionalString,
  measuredRequests: Schema.optionalKey(Schema.Number),
  tokens: Schema.optionalKey(Schema.Record(Schema.String, Schema.Number)),
});
export type LocalUsage = typeof LocalUsage.Type;

export const LocalControllerLink = Schema.Struct({
  id: OptionalString,
  name: OptionalString,
  url: Schema.String,
  self: Schema.Boolean,
  reachable: Schema.Boolean,
  error: OptionalString,
  seenAt: Schema.optionalKey(OptionalString),
  usage: Schema.optionalKey(Schema.Array(LocalUsage)),
});
export type LocalControllerLink = typeof LocalControllerLink.Type;

export const LocalJob = Schema.Struct({
  id: Schema.String,
  recipeId: Schema.String,
  gpus: Schema.Array(Schema.Number),
  port: Schema.Number,
  container: Schema.String,
  phase: Schema.Literals([
    "pending",
    "pulling",
    "downloading",
    "starting",
    "ready",
    "failed",
    "stopped",
  ]),
  progress: Schema.NullOr(Schema.Number),
  message: OptionalString,
  startedAt: Schema.String,
  updatedAt: Schema.String,
});
export type LocalJob = typeof LocalJob.Type;

const LocalControllerInfo = Schema.Struct({
  id: Schema.String,
  name: Schema.String,
  url: Schema.String,
  version: Schema.String,
});

export const LocalSnapshot = Schema.Struct({
  controller: LocalControllerInfo,
  generatedAt: Schema.String,
  hardware: LocalHardware,
  auto: OptionalString,
  endpoints: Schema.Array(LocalEndpoint),
  models: Schema.Array(
    Schema.Struct({ id: Schema.String, live: Schema.Boolean, requests: Schema.Number }),
  ),
  controllers: Schema.Array(LocalControllerLink),
  jobs: Schema.Array(LocalJob),
  usage: Schema.Array(LocalUsage),
});
export type LocalSnapshot = typeof LocalSnapshot.Type;

export const LocalRecipe = Schema.Struct({
  id: Schema.String,
  model: Schema.String,
  card: Schema.String,
  engine: Schema.String,
  cards: Schema.Number,
  ctx: Schema.Number,
  tps: Schema.NullOr(Schema.Number),
  fits: Schema.Boolean,
  blocked: OptionalString,
});
export type LocalRecipe = typeof LocalRecipe.Type;

export const LocalRecipes = Schema.Struct({ recipes: Schema.Array(LocalRecipe) });
export type LocalRecipes = typeof LocalRecipes.Type;

const always = () => true;
const zero = (v: string) => v.trim() !== "" && Number(v) === 0;
const graphsOff = (v: string) => /cudagraph_mode"?\s*[:=]\s*"?none/i.test(v);
const none = (v: string) => /^"?none"?$/i.test(v);
const OFF_LEVELS = "0|1|2|none|no_compilation|dynamo_as_is|dynamo_once|stock_torch_compile|dynamo_trace_once";
const levelOff = (v: string) => new RegExp(`^"?(${OFF_LEVELS})"?$`, "i").test(v.trim());
const configOff = (v: string) =>
  graphsOff(v) || new RegExp(`(?<!\\w)"?(level|mode)"?\\s*[:=]\\s*"?(${OFF_LEVELS})\\b`, "i").test(v);

export const FORBIDDEN_ENGINE_ARGS: ReadonlyArray<{ flag: string; when: (value: string) => boolean }> = [
  { flag: "--enforce-eager", when: always },
  { flag: "-O0", when: always },
  { flag: "-O", when: (v) => zero(v) || configOff(v) },
  { flag: "--optimization-level", when: zero },
  { flag: "--compilation-config", when: configOff },
  { flag: "-cc", when: configOff },
  { flag: "-O.cudagraph_mode", when: none },
  { flag: "-cc.cudagraph_mode", when: none },
  { flag: "--compilation-config.cudagraph_mode", when: none },
  { flag: "-O.level", when: levelOff },
  { flag: "-cc.level", when: levelOff },
  { flag: "--compilation-config.level", when: levelOff },
  { flag: "-O.mode", when: levelOff },
  { flag: "-cc.mode", when: levelOff },
  { flag: "--compilation-config.mode", when: levelOff },
  { flag: "--override-generation-config", when: (v) => /max_(new_)?tokens/i.test(v) },
  { flag: "--generation-config", when: (v) => !/^(auto|vllm)$/i.test(v.trim()) },
  { flag: "--disable-cuda-graph", when: always },
  { flag: "--cuda-graph-max-bs", when: zero },
  { flag: "--max-tokens", when: always },
  { flag: "--max-new-tokens", when: always },
  { flag: "--default-max-tokens", when: always },
  { flag: "--max-completion-tokens", when: always },
  { flag: "--n-predict", when: always },
  { flag: "--predict", when: always },
  { flag: "-n", when: always },
];

const names = (name: string, flag: string) =>
  name === flag || (name.startsWith("--") && name.length > 2 && !flag.includes(".") && flag.startsWith(name));

export const forbiddenEngineArg = (args: ReadonlyArray<string>): string | undefined => {
  for (const [i, arg] of args.entries()) {
    const eq = arg.indexOf("=");
    const next = args[i + 1] ?? "";
    const { name, value, text } =
      eq < 0 ? { name: arg, value: next, text: `${arg} ${next}` } : { name: arg.slice(0, eq), value: arg.slice(eq + 1), text: arg };
    for (const { flag, when } of FORBIDDEN_ENGINE_ARGS) {
      if (names(name, flag) && when(value)) return when === always ? arg : text;
    }
  }
  return undefined;
};

export const FORBIDDEN_ENGINE_ENV: ReadonlyArray<string> = ["GGML_CUDA_DISABLE_GRAPHS"];

export const forbiddenEngineEnv = (names: ReadonlyArray<string>): string | undefined => names.find((n) => FORBIDDEN_ENGINE_ENV.includes(n));

export const EngineArgs = Schema.Array(Schema.String);

export const LocalRunRequest = Schema.Struct({
  gpus: Schema.optionalKey(Schema.Array(Schema.Number)),
  args: EngineArgs.pipe(Schema.withDecodingDefaultKey(Effect.succeed([]))),
  dryRun: Schema.optionalKey(Schema.Boolean),
  replace: Schema.optionalKey(Schema.Boolean),
});
export type LocalRunRequest = typeof LocalRunRequest.Type;

export const LocalPeerRequest = Schema.Struct({
  url: Schema.String,
  remove: Schema.optionalKey(Schema.Boolean),
});
export const LocalDeployRequest = Schema.Struct({
  ip: Schema.String,
  name: Schema.String,
  user: Schema.optionalKey(Schema.String),
});
export const LocalNameRequest = Schema.Struct({
  name: Schema.Trim.check(Schema.isMinLength(1), Schema.isMaxLength(64)),
});

export const LocalTailnet = Schema.Struct({
  available: Schema.Boolean,
  devices: Schema.Array(
    Schema.Struct({
      name: Schema.String,
      ip: Schema.String,
      os: Schema.String,
      controller: Schema.NullOr(
        Schema.Struct({ id: Schema.String, name: Schema.String, url: Schema.String }),
      ),
      linked: Schema.Boolean,
    }),
  ),
});
export type LocalTailnet = typeof LocalTailnet.Type;

export const LocalNode = Schema.Struct({
  controller: LocalControllerInfo,
  endpoints: Schema.Array(LocalEndpoint),
  usage: Schema.Array(LocalUsage),
  peers: Schema.Array(Schema.String),
});
export type LocalNode = typeof LocalNode.Type;

export const LocalRegistryVariant = Schema.Struct({
  id: Schema.String,
  status: Schema.String,
  engine: Schema.String,
  hardwareId: Schema.String,
  hardwareCount: Schema.Number,
  format: OptionalString,
  precision: OptionalString,
  sizeGb: Schema.NullOr(Schema.Number),
  launchKind: Schema.String,
  evidence: Schema.Boolean,
  recommended: Schema.Boolean,
  fits: Schema.Boolean,
});
export type LocalRegistryVariant = typeof LocalRegistryVariant.Type;

export const LocalRegistryMatch = Schema.Struct({
  name: Schema.String,
  memoryGb: Schema.NullOr(Schema.Number),
  count: Schema.Number,
  hardwareId: OptionalString,
  hardwareName: OptionalString,
});
export type LocalRegistryMatch = typeof LocalRegistryMatch.Type;

export const LocalRegistry = Schema.Struct({
  commit: OptionalString,
  error: OptionalString,
  matches: Schema.Array(LocalRegistryMatch),
  total: Schema.Number,
  models: Schema.Array(
    Schema.Struct({ repo: Schema.String, variants: Schema.Array(LocalRegistryVariant) }),
  ),
  downloads: Schema.Record(Schema.String, Schema.String),
});
export type LocalRegistry = typeof LocalRegistry.Type;

export const LocalRegistryRecord = Schema.Struct({
  recipe: Schema.Unknown,
  modelInstance: Schema.Unknown,
  model: Schema.Unknown,
  hardware: Schema.Unknown,
  command: OptionalString,
  weights: Schema.NullOr(
    Schema.Struct({ repo: Schema.String, revision: OptionalString, include: OptionalString }),
  ),
});
export type LocalRegistryRecord = typeof LocalRegistryRecord.Type;

export const LocalDownloadRequest = Schema.Struct({ recipeId: Schema.String });
export const LocalShareRequest = Schema.Struct({
  port: Schema.Number,
  confirm: Schema.optionalKey(Schema.Boolean),
  dryRun: Schema.optionalKey(Schema.Boolean),
});
export type LocalShareRequest = typeof LocalShareRequest.Type;

export const LocalSharePreview = Schema.Struct({
  target: Schema.String,
  branch: Schema.String,
  title: Schema.String,
  body: Schema.String,
  files: Schema.Array(Schema.Struct({ path: Schema.String, record: Schema.Unknown })),
  reused: Schema.Array(Schema.String),
  redactions: Schema.Array(Schema.String),
  issues: Schema.Array(Schema.String),
  blockers: Schema.Array(Schema.String),
});
export type LocalSharePreview = typeof LocalSharePreview.Type;

export const LocalShareResult = Schema.Struct({
  url: OptionalString,
  commands: Schema.Array(Schema.String),
});
export type LocalShareResult = typeof LocalShareResult.Type;

export const LocalTelemetry = Schema.Struct({
  generatedAt: Schema.String,
  engines: Schema.Array(
    Schema.Struct({
      port: Schema.Number,
      models: Schema.Array(Schema.String),
      kind: OptionalString,
      loadedAt: OptionalString,
    }),
  ),
  live: Schema.Struct({
    decodeTps: OptionalNumber,
    running: OptionalNumber,
    waiting: OptionalNumber,
    kvPercent: OptionalNumber,
    ttftMs: OptionalNumber,
  }),
  peaks: Schema.Struct({ running: OptionalNumber, kvPercent: OptionalNumber, ttftBestMs: OptionalNumber }),
  gpus: Schema.Array(LocalGpuTelemetry),
  memory: Schema.Struct({ totalBytes: Schema.Number, freeBytes: Schema.Number }),
  history: Schema.optionalKey(
    Schema.Struct({
      decode: Schema.Struct({ start: Schema.String, stepSeconds: Schema.Number, values: Schema.Array(Schema.Number) }),
      days: Schema.Array(Schema.Struct({ day: Schema.String, prompt: Schema.Number, generation: Schema.Number })),
    }),
  ),
});
export type LocalTelemetry = typeof LocalTelemetry.Type;
