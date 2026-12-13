import { invoke } from "@tauri-apps/api/core";

export type Target = { env: string } | { arg: string };
export type FieldKind = "port" | "select" | "multiselect" | "text" | "toggle";

export interface Field {
  key: string;
  label: string;
  kind: FieldKind;
  target?: Target;
  default?: unknown;
  targetEditable: boolean;
}

export interface Profile {
  id: string;
  name: string;
  fields: Field[];
}

export interface App {
  id: string;
  name: string;
  path: string;
  profileId: string;
  values: Record<string, unknown>;
  targets: Record<string, Target>;
  extraEnv: Record<string, string>;
}

export interface Group {
  id: string;
  name: string;
  appIds: string[];
  waitForReady: boolean;
}

export type RunState = "stopped" | "starting" | "running" | "stopping" | "crashed";

export interface StateEvent {
  id: string;
  state: RunState;
  url: string | null;
  exitCode: number | null;
}

export interface Snapshot {
  config: { apps: App[]; groups: Group[] };
  profiles: Profile[];
  states: StateEvent[];
}

export const api = {
  getState: () => invoke<Snapshot>("get_state"),
  addApp: (path: string) => invoke<App>("add_app", { path }),
  saveApp: (app: App) => invoke<void>("save_app", { app }),
  removeApp: (id: string) => invoke<void>("remove_app", { id }),
  saveGroup: (group: Group) => invoke<void>("save_group", { group }),
  removeGroup: (id: string) => invoke<void>("remove_group", { id }),
  appOptions: (id: string) => invoke<Record<string, string[]>>("app_options", { id }),
  portIsFree: (port: number) => invoke<boolean>("port_is_free", { port }),
  freePort: (start: number) => invoke<number | null>("free_port", { start }),
  startApp: (id: string) => invoke<void>("start_app", { id }),
  stopApp: (id: string) => invoke<void>("stop_app", { id }),
  restartApp: (id: string) => invoke<void>("restart_app", { id }),
  startGroup: (id: string) => invoke<void>("start_group", { id }),
  stopGroup: (id: string) => invoke<void>("stop_group", { id }),
  getBuffer: (id: string) => invoke<string>("get_buffer", { id }),
};

export const isActive = (s?: RunState) => s === "starting" || s === "running" || s === "stopping";
