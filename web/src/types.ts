export type CaseStatus = "pass" | "fail" | "unsafe" | "skipped" | "error";

export interface FieldDiff {
  path: string;
  oracle: string;
  postgres: string;
  note?: string | null;
}

export interface CallArgs {
  values: Record<string, unknown>;
  trap_tags: string[];
}

export interface CaseResult {
  pair_id: string;
  oracle_routine: string;
  postgres_routine: string;
  status: CaseStatus;
  inputs: CallArgs;
  diffs: FieldDiff[];
  unsafe_findings: string[];
  shrunk_inputs?: CallArgs | null;
  duration_ms: number;
  error?: string | null;
  oracle?: unknown;
  postgres?: unknown;
  table_deltas_oracle?: unknown;
  table_deltas_postgres?: unknown;
}

export interface RunReport {
  run_id: string;
  project: string;
  environment: string;
  summary: {
    total: number;
    passed: number;
    failed: number;
    unsafe_blocked: number;
    skipped: number;
    errors: number;
  };
  governance: {
    generated_at: string;
    mode: string;
    postgres_flavour: string;
    oracle_target: string;
    postgres_target: string;
  };
  cases: CaseResult[];
  approval?: {
    status: string;
    reviewer?: string | null;
    notes?: string | null;
    reviewed_at?: string | null;
  };
}

export interface RunListItem {
  id: string;
  project: string;
  environment: string;
  flavour: string;
  created_at: string;
  total: number;
  passed: number;
  failed: number;
  unsafe_blocked: number;
  approval_status: string;
}
