import { useEffect, useMemo, useState } from "react";
import { decide, loadRun, loadRuns } from "../api";
import type { CaseResult, RunListItem, RunReport } from "../types";

const FLAVOURS = ["", "community", "demo"];

export default function Dashboard() {
  const [runs, setRuns] = useState<RunListItem[]>([]);
  const [flavour, setFlavour] = useState("");
  const [environment, setEnvironment] = useState("");
  const [selectedId, setSelectedId] = useState<string | null>(null);
  const [report, setReport] = useState<RunReport | null>(null);
  const [caseIdx, setCaseIdx] = useState(0);
  const [statusFilter, setStatusFilter] = useState("");
  const [reviewer, setReviewer] = useState("qa-lead");
  const [notes, setNotes] = useState("");
  const [error, setError] = useState<string | null>(null);
  const [notice, setNotice] = useState<string | null>(null);

  useEffect(() => {
    loadRuns()
      .then((items) => {
        setRuns(items);
        if (items[0]) setSelectedId(items[0].id);
      })
      .catch((e: Error) => setError(e.message));
  }, []);

  useEffect(() => {
    if (!selectedId) {
      setReport(null);
      return;
    }
    let cancelled = false;
    loadRun(selectedId)
      .then((r) => {
        if (cancelled) return;
        setReport(r);
        setCaseIdx(0);
      })
      .catch((e: Error) => {
        if (!cancelled) setError(e.message);
      });
    return () => {
      cancelled = true;
    };
  }, [selectedId]);

  const filtered = useMemo(
    () =>
      runs.filter(
        (r) =>
          (!flavour || r.flavour === flavour) &&
          (!environment || r.environment === environment),
      ),
    [runs, flavour, environment],
  );

  useEffect(() => {
    setNotice(null);
    if (filtered.length === 0) {
      setSelectedId(null);
      setReport(null);
      return;
    }
    if (!filtered.some((r) => r.id === selectedId)) {
      setSelectedId(filtered[0].id);
    }
  }, [filtered, selectedId]);

  const visibleCases = useMemo(() => {
    if (!report) return [];
    return report.cases
      .map((c, i) => ({ c, i }))
      .filter(({ c }) => !statusFilter || c.status === statusFilter);
  }, [report, statusFilter]);

  useEffect(() => {
    const onKey = (e: KeyboardEvent) => {
      if (!visibleCases.length) return;
      const pos = visibleCases.findIndex(({ i }) => i === caseIdx);
      if (e.key === "j") {
        const next = visibleCases[Math.min(visibleCases.length - 1, Math.max(0, pos) + 1)];
        if (next) setCaseIdx(next.i);
      }
      if (e.key === "k") {
        const prev = visibleCases[Math.max(0, (pos < 0 ? 0 : pos) - 1)];
        if (prev) setCaseIdx(prev.i);
      }
    };
    window.addEventListener("keydown", onKey);
    return () => window.removeEventListener("keydown", onKey);
  }, [visibleCases, caseIdx]);

  const current: CaseResult | undefined = report?.cases[caseIdx];
  const environments = Array.from(new Set(runs.map((r) => r.environment)));

  async function onDecide(action: "approve" | "reject") {
    if (!selectedId || !report) return;
    try {
      await decide(selectedId, action, reviewer, notes);
      const refreshed = await loadRun(selectedId);
      setReport(refreshed);
      setRuns((items) =>
        items.map((r) =>
          r.id === selectedId ? { ...r, approval_status: action === "approve" ? "approved" : "rejected" } : r,
        ),
      );
      setNotice(null);
    } catch {
      const status = action === "approve" ? "approved" : "rejected";
      setReport({
        ...report,
        approval: {
          status,
          reviewer,
          notes,
          reviewed_at: new Date().toISOString(),
        },
      });
      setRuns((items) =>
        items.map((r) => (r.id === selectedId ? { ...r, approval_status: status } : r)),
      );
      setNotice("Saved locally for this demo session. Start the Team Server to persist approvals.");
    }
  }

  return (
    <div className="content">
      {error && <p className="muted">{error}</p>}
      {report && filtered.length > 0 && (
        <div className="kpis">
          <div className="kpi"><span className="muted">Total</span><b>{report.summary.total}</b></div>
          <div className="kpi"><span className="muted">Passed</span><b>{report.summary.passed}</b></div>
          <div className="kpi"><span className="muted">Failed</span><b>{report.summary.failed}</b></div>
          <div className="kpi"><span className="muted">Unsafe</span><b>{report.summary.unsafe_blocked}</b></div>
          <div className="kpi">
            <span className="muted">Sign-off</span>
            <b>
              <span className={`pill ${report.approval?.status ?? "pending"}`}>
                {(report.approval?.status ?? "pending").toUpperCase()}
              </span>
            </b>
          </div>
        </div>
      )}

      <div className="toolbar">
        <select value={flavour} onChange={(e) => setFlavour(e.target.value)}>
          {FLAVOURS.map((f) => (
            <option key={f} value={f}>
              {f || "All PostgreSQL targets"}
            </option>
          ))}
        </select>
        <select value={environment} onChange={(e) => setEnvironment(e.target.value)}>
          <option value="">All environments</option>
          {environments.map((env) => (
            <option key={env}>{env}</option>
          ))}
        </select>
        <select value={statusFilter} onChange={(e) => setStatusFilter(e.target.value)}>
          <option value="">All case statuses</option>
          <option value="fail">Fail</option>
          <option value="pass">Pass</option>
          <option value="unsafe">Unsafe</option>
        </select>
        {selectedId && (
          <button
            className="btn"
            onClick={() =>
              exportEvidence(selectedId).then((msg) => setNotice(msg)).catch((e: Error) => setError(e.message))
            }
          >
            Export evidence pack
          </button>
        )}
        {notice && <span className="muted">{notice}</span>}
      </div>

      <div className="card table-wrap" style={{ marginBottom: 16, padding: 0 }}>
        {filtered.length === 0 ? (
          <p className="empty">No runs match these filters. Clear the target or environment filter to see the offline demo fixture.</p>
        ) : (
          <table>
            <thead>
              <tr>
                <th>Run</th>
                <th>Project</th>
                <th>Environment</th>
                <th>Target</th>
                <th>Pass</th>
                <th>Fail</th>
                <th>Approval</th>
              </tr>
            </thead>
            <tbody>
              {filtered.map((r) => (
                <tr
                  key={r.id}
                  className={`clickable ${selectedId === r.id ? "selected" : ""}`}
                  onClick={() => setSelectedId(r.id)}
                >
                  <td className="mono">{r.id.slice(0, 8)}</td>
                  <td>{r.project}</td>
                  <td>{r.environment}</td>
                  <td>{r.flavour}</td>
                  <td>{r.passed}</td>
                  <td>{r.failed}</td>
                  <td>
                    <span className={`pill ${r.approval_status}`}>{r.approval_status}</span>
                  </td>
                </tr>
              ))}
            </tbody>
          </table>
        )}
      </div>

      {report && current && filtered.some((r) => r.id === selectedId) && (
        <div className="split-layout">
          <div className="case-list">
            {visibleCases.length === 0 && <p className="empty">No cases match this status filter.</p>}
            {visibleCases.map(({ c, i }) => (
              <div
                key={`${c.pair_id}-${i}`}
                className={`case-item ${i === caseIdx ? "active" : ""}`}
                onClick={() => setCaseIdx(i)}
              >
                <span className={`pill ${c.status}`}>{c.status}</span>{" "}
                <span className="mono" style={{ fontSize: 12 }}>
                  {c.oracle_routine}
                </span>
                <div className="muted case-meta">
                  {c.inputs.trap_tags.join(", ") || "generated"} · {formatInputs(c)}
                </div>
              </div>
            ))}
          </div>
          <div className="inspector">
            <div style={{ display: "flex", justifyContent: "space-between", gap: 12 }}>
              <div>
                <div className="muted" style={{ fontSize: 12 }}>
                  {current.oracle_routine} ↔ {current.postgres_routine}
                </div>
                <h2 style={{ margin: "6px 0" }}>Routine diff</h2>
              </div>
              <span className={`pill ${current.status}`}>{current.status}</span>
            </div>
            <p className="muted">Keyboard: j / k to move between cases.</p>
            <div className="inputs-panel">
              <div className="path">Inputs</div>
              <pre>{JSON.stringify(current.inputs.values, null, 2)}</pre>
              <div className="muted">Traps: {current.inputs.trap_tags.join(", ") || "none"}</div>
            </div>
            {current.diffs.map((d) => (
              <DiffBlock key={d.path} title={d.path} oracle={d.oracle} postgres={d.postgres} note={d.note} />
            ))}
            {Boolean(current.oracle) && Boolean(current.postgres) && current.diffs.length === 0 && (
              <DiffBlock
                title="Captured outputs"
                oracle={summarizeOutcome(current.oracle)}
                postgres={summarizeOutcome(current.postgres)}
              />
            )}
            {current.shrunk_inputs && (
              <div className="inputs-panel">
                <div className="path">Minimal reproducer</div>
                <pre>{JSON.stringify(current.shrunk_inputs.values, null, 2)}</pre>
              </div>
            )}
            {current.unsafe_findings.length > 0 && (
              <p>Unsafe: {current.unsafe_findings.join(", ")}</p>
            )}
            <div className="toolbar" style={{ marginTop: 16 }}>
              <input value={reviewer} onChange={(e) => setReviewer(e.target.value)} placeholder="Reviewer" />
              <input className="notes" value={notes} onChange={(e) => setNotes(e.target.value)} placeholder="Review notes" />
              <button className="btn primary" onClick={() => onDecide("approve")}>
                Approve cutover
              </button>
              <button className="btn danger" onClick={() => onDecide("reject")}>
                Reject
              </button>
            </div>
            {report.approval?.reviewed_at && (
              <p className="muted">
                {report.approval.status} by {report.approval.reviewer} at {report.approval.reviewed_at}
                {report.approval.notes ? ` — ${report.approval.notes}` : ""}
              </p>
            )}
          </div>
        </div>
      )}
    </div>
  );
}

async function exportEvidence(id: string) {
  try {
    const res = await fetch(`/api/runs/${id}/evidence`);
    if (!res.ok) throw new Error("evidence unavailable");
    const blob = await res.blob();
    downloadBlob(blob, "pgparity-evidence.zip");
    return "Downloaded pgparity-evidence.zip";
  } catch {
    const report = await fetch("/demo-run.json").then((r) => r.blob());
    downloadBlob(report, "pgparity-demo-run.json");
    return "Team Server export unavailable; downloaded the sample run JSON.";
  }
}

function downloadBlob(blob: Blob, name: string) {
  const url = URL.createObjectURL(blob);
  const a = document.createElement("a");
  a.href = url;
  a.download = name;
  a.click();
  URL.revokeObjectURL(url);
}

function formatInputs(c: CaseResult): string {
  const entries = Object.entries(c.inputs.values);
  if (entries.length === 0) return "no args";
  return entries
    .map(([k, v]) => `${k}=${typeof v === "object" ? JSON.stringify(v) : String(v)}`)
    .join(" ");
}

function summarizeOutcome(value: unknown): string {
  try {
    return JSON.stringify(value, null, 2);
  } catch {
    return String(value);
  }
}

function DiffBlock({
  title,
  oracle,
  postgres,
  note,
}: {
  title: string;
  oracle: string;
  postgres: string;
  note?: string | null;
}) {
  return (
    <div className="diff">
      <div className="path">{title}</div>
      <div className="split">
        <div>
          <h4>Oracle</h4>
          <pre className="ora">{oracle}</pre>
        </div>
        <div>
          <h4>PostgreSQL</h4>
          <pre className="pg">{postgres}</pre>
        </div>
      </div>
      {note && <div className="muted">{note}</div>}
    </div>
  );
}
