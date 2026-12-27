import type { RunListItem, RunReport } from "./types";

async function getJson<T>(url: string): Promise<T> {
  const res = await fetch(url);
  if (!res.ok) throw new Error(`${url} ${res.status}`);
  return res.json() as Promise<T>;
}

export async function loadRuns(): Promise<RunListItem[]> {
  try {
    return await getJson<RunListItem[]>("/api/runs");
  } catch {
    const report = await loadDemoReport();
    return [
      {
        id: report.run_id,
        project: report.project,
        environment: report.environment,
        flavour: report.governance.postgres_flavour,
        created_at: report.governance.generated_at,
        total: report.summary.total,
        passed: report.summary.passed,
        failed: report.summary.failed,
        unsafe_blocked: report.summary.unsafe_blocked,
        approval_status: "pending",
      },
    ];
  }
}

export async function loadRun(id: string): Promise<RunReport> {
  try {
    return await getJson<RunReport>(`/api/runs/${id}`);
  } catch {
    return loadDemoReport();
  }
}

export async function loadDemoReport(): Promise<RunReport> {
  return getJson<RunReport>("/demo-run.json");
}

export async function decide(
  id: string,
  action: "approve" | "reject",
  reviewer: string,
  notes: string,
): Promise<void> {
  const res = await fetch(`/api/runs/${id}/${action}`, {
    method: "POST",
    headers: { "Content-Type": "application/json" },
    body: JSON.stringify({ reviewer, notes }),
  });
  if (!res.ok) throw new Error("decision failed");
}
