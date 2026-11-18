import type { Commands, Events } from "./app.js";

type Known<T> = [keyof T] extends [never] ? string : Extract<keyof T, string>;
type Field<T, K, F extends string, Fallback> = K extends keyof T ? (T[K] extends { [P in F]: infer V } ? V : Fallback) : Fallback;

export type CommandId = Known<Commands>;
export type ArgsOf<K extends string> = Field<Commands, K, "args", unknown>;
export type ResultOf<K extends string> = Field<Commands, K, "result", unknown>;
export type EventName = Known<Events>;
export type PayloadOf<K extends string> = K extends keyof Events ? Events[K] : unknown;
export type HookPoint = "before-command" | "after-command" | "before-save" | "before-export";

export type LogLevel = "debug" | "info" | "warn" | "error";

export interface CallError extends Error {
  code: number;
}

export interface LeaseView {
  buffer: ArrayBuffer;
  width: number;
  height: number;
  format: string;
  writable: boolean;
}

export declare class Step {
  readonly index: number;
  value(): { $step: number };
  at(path: string): { $step: number; path: string };
}

export declare class Batch {
  run<K extends CommandId>(id: K, args?: ArgsOf<K>): Step;
  op(op: string, args?: unknown): Step;
  readonly steps: { op: string; args: unknown }[];
  commit(): Promise<unknown[]>;
}

export declare function call(op: string, args?: unknown): Promise<unknown>;
export declare function log(level: LogLevel, ...parts: unknown[]): void;
export declare function lease(id: number): LeaseView;

export declare const app: {
  run<K extends CommandId>(id: K, args?: ArgsOf<K>): Promise<ResultOf<K>>;
  batch(): Batch;
  commands(): Promise<unknown>;
  describe(id: CommandId): Promise<unknown>;
};

export type EventFrame = { events: { name: EventName; payload: unknown }[] };

export declare const events: {
  subscribe(names: EventName[]): Promise<void>;
  unsubscribe(names: EventName[]): Promise<void>;
  subscribed(): EventName[];
  deliver(frame: EventFrame): Promise<unknown[]>;
  on<K extends EventName>(name: K, handler: (payload: PayloadOf<K>) => unknown): Promise<() => Promise<void>>;
};

export type Fired =
  | { hook: "before-command"; command: CommandId; args: unknown }
  | { hook: Exclude<HookPoint, "before-command">; payload: unknown };

export type Verdict = Record<string, never> | { id?: CommandId; args: unknown } | { cancel: true; reason: string };

export declare const verdict: {
  continue(): Verdict;
  rewrite<K extends CommandId>(args: ArgsOf<K>, id?: K): Verdict;
  cancel(reason: string): Verdict;
};

export declare const hooks: {
  readonly points: readonly HookPoint[];
  subscribe(points: HookPoint[]): Promise<void>;
  unsubscribe(points: HookPoint[]): Promise<void>;
  subscribed(): HookPoint[];
  handle(handler: (fired: Fired) => Verdict | void | Promise<Verdict | void>): (action: unknown) => Promise<Verdict>;
};

export type Node = { type: string; [field: string]: unknown };
export type Rgba = [number, number, number, number];
export type TreeItem = { key: string; label: string; children?: TreeItem[] };
export type Surface =
  | { surface: "dock"; key: string; title: string; side?: "left" | "right" | "bottom"; tab_with?: string }
  | { surface: "window"; key: string; title: string; host?: "craft-window" | "viewport"; kind?: "floating" | "palette" | "modal"; size?: [number, number] }
  | { surface: "overlay"; key: string; target: string }
  | { surface: "tool"; key: string; label: string; icon: string; options?: Node };

export declare const ui: {
  dock(key: string, title: string, options?: { side?: "left" | "right" | "bottom"; tab_with?: string }): Surface;
  window(key: string, title: string, options?: { host?: "craft-window" | "viewport"; kind?: "floating" | "palette" | "modal"; size?: [number, number] }): Surface;
  overlay(key: string, target: string): Surface;
  tool(key: string, label: string, icon: string, options?: { options?: Node }): Surface;
  show(surface: Surface, rev: number, tree: Node): Promise<unknown>;
  update(key: string, rev: number, tree: Node): Promise<unknown>;
  close(key: string): Promise<unknown>;
  column(children: Node[]): Node;
  row(children: Node[]): Node;
  label(text: string): Node;
  button(id: string, label: string): Node;
  curveEditor(id: string, label: string, points: [number, number][]): Node;
  gradientEditor(id: string, label: string, stops: { at: number; rgba: Rgba }[]): Node;
  colorWheel(id: string, label: string, rgba: Rgba): Node;
  imageView(id: string, label: string, lease: string, width: number, height: number): Node;
  tree(id: string, label: string, items: TreeItem[]): Node;
  treeItem(key: string, label: string, children?: TreeItem[]): TreeItem;
  split(id: string, axis: "horizontal" | "vertical", ratio: number, first: Node, second: Node): Node;
};

export interface Layout {
  order?: "nchw" | "nhwc";
  channels?: number;
  mean?: number[];
  std?: number[];
}

export interface Model {
  readonly handle: string;
  readonly inputs: unknown;
  readonly outputs: unknown;
  run(image: number, options?: { layout?: Layout; output?: number }): Promise<unknown>;
  unload(): Promise<void>;
}

export declare const nn: {
  load(model: string | { lease: number; bytes: number }, options?: { sha256?: string }): Promise<Model>;
};

export declare const kernels: {
  run(name: string, args: unknown): Promise<unknown>;
};

export interface GpuEffect {
  readonly wgsl: string;
  readonly entry: string;
  readonly workgroup: [number, number, number];
  readonly params: string[];
}

export declare const gpu: {
  effect(declaration: { wgsl: string; entry: string; workgroup?: [number, number, number]; params?: string[] }): GpuEffect;
};

declare const craft: {
  app: typeof app;
  call: typeof call;
  events: typeof events;
  gpu: typeof gpu;
  hooks: typeof hooks;
  kernels: typeof kernels;
  lease: typeof lease;
  log: typeof log;
  nn: typeof nn;
  ui: typeof ui;
  verdict: typeof verdict;
};
export default craft;
