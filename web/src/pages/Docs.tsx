import { Link } from "react-router-dom";

const COMMANDS = [
  ["pgparity discover", "Read Oracle and PostgreSQL dictionaries and pair routines."],
  ["pgparity generate", "Emit trap-aware inputs from sample rows and semantic traps."],
  ["pgparity run", "Execute both sides under rollback, diff, shrink, and write reports."],
  ["pgparity report", "Rebuild HTML and JUnit from a JSON run file."],
  ["pgparity upload", "POST a JSON run to the Team Server with an API token."],
  ["pgparity demo", "Run the full pipeline offline against the built-in engines."],
];

export default function Docs() {
  return (
    <div className="content docs">
      <div className="kicker">Quickstart</div>
      <h1>Install, run, and sign off</h1>
      <p className="lead">
        Build the single binary, prove the offline demo, then point the same CLI at
        disposable Oracle and PostgreSQL clones. A pass means no difference was
        found on the generated inputs.
      </p>

      <div className="card">
        <h2>1. Build</h2>
        <pre>{`cargo build -p pgparity-cli --release
./target/release/pgparity --help`}</pre>
      </div>
      <div className="card">
        <h2>2. Offline demo</h2>
        <pre>{`pgparity demo --out ./pgparity-out
pgparity discover --demo
pgparity generate --demo
pgparity report --input ./pgparity-out/pgparity-run.json --out ./pgparity-out`}</pre>
      </div>
      <div className="card">
        <h2>3. Live clones</h2>
        <pre>{`docker compose -f docker/docker-compose.yml up -d
pgparity run \\
  --oracle-url oracle://hr:hr@127.0.0.1:1521/FREEPDB1 \\
  --postgres-url postgres://hr:hr@127.0.0.1:5432/hr \\
  --oracle-schema HR --postgres-schema hr \\
  --out ./pgparity-out`}</pre>
        <p className="muted">
          Unsafe routines stay blocked unless you pass both <code>--allow-unsafe</code> and{" "}
          <code>--disposable</code>.
        </p>
      </div>
      <div className="card">
        <h2>CLI</h2>
        <table>
          <thead>
            <tr>
              <th>Command</th>
              <th>Purpose</th>
            </tr>
          </thead>
          <tbody>
            {COMMANDS.map(([cmd, purpose]) => (
              <tr key={cmd}>
                <td className="mono">{cmd}</td>
                <td>{purpose}</td>
              </tr>
            ))}
          </tbody>
        </table>
      </div>
      <div className="card">
        <h2>Frozen experimental Team Server</h2>
        <p className="muted">
          The Team Server and dashboard are frozen experimental prototypes. They
          are not part of the CLI release and are not production-hardened.
        </p>
        <pre>{`cargo build -p pgparity-server
cd web && npm install && npm run build && cd ..
./target/debug/pgparity-server --web-dir web/dist
pgparity upload --input ./pgparity-out/pgparity-run.json --server-url http://127.0.0.1:8787`}</pre>
        <p>
          <Link to="/dashboard">Open the experimental dashboard</Link>
        </p>
      </div>
    </div>
  );
}
