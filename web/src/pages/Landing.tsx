import { Link } from "react-router-dom";

const INSTALL = `cargo install --path crates/pgparity-cli
pgparity demo --out ./pgparity-out
pgparity discover --demo
pgparity run --demo --out ./pgparity-out`;

export default function Landing() {
  return (
    <div className="hero">
      <div className="kicker">Oracle → PostgreSQL behaviour parity</div>
      <h1>Prove converted PL/SQL still behaves the same.</h1>
      <p className="lead">
        pgparity is a vendor-neutral, single-binary tester for stored routines. It
        executes the same procedure on Oracle and PostgreSQL, diffs return values,
        OUT parameters, ref-cursors, exceptions, and table side effects, then rolls
        back. Converters stop at “it compiles”. pgparity checks the business logic.
      </p>
      <div className="hero-actions">
        <Link className="btn primary" to="/dashboard">
          Open experimental dashboard
        </Link>
        <a className="btn" href="/sample-report.html">
          Sample HTML sign-off
        </a>
      </div>

      <div className="grid-2">
        <div className="card">
          <h2 style={{ marginTop: 0 }}>Install and run</h2>
          <p className="muted">
            No JVM, Python, or Oracle Instant Client. Live clones use Oracle’s
            pure-Rust thin driver and native PostgreSQL connectivity. This
            repository has exercised community PostgreSQL.
          </p>
          <CodeBlock text={INSTALL} />
        </div>
        <div className="card">
          <h2 style={{ marginTop: 0 }}>What a pass means</h2>
          <p className="muted">
            A pass means no difference was found on the generated inputs. It is not
            a formal proof. Run only against disposable test clones. Routines that
            COMMIT, use autonomous transactions, or touch files/HTTP are refused
            unless <code>--allow-unsafe --disposable</code> is set.
          </p>
          <p className="muted">
            The Team Server and this dashboard are frozen experimental prototypes.
            They are not part of the CLI release and are not production-hardened.
          </p>
        </div>
      </div>

      <div className="card" style={{ marginTop: 16 }}>
        <h2 style={{ marginTop: 0 }}>Architecture</h2>
        <p className="muted">
          CLI discovers ALL_PROCEDURES / pg_proc, pairs packages to schemas or
          prefixed functions, generates trap-aware inputs (`''` vs NULL, DATE time
          components, CHAR padding, NUMBER rounding, 0/1/many rows), executes both
          sides under rollback, shrinks failures, and writes JUnit, JSON, and HTML
          evidence. Air-gapped use needs only the binary.
        </p>
      </div>
    </div>
  );
}

function CodeBlock({ text }: { text: string }) {
  return (
    <div className="codeblock">
      <button
        className="btn copy"
        onClick={() => navigator.clipboard.writeText(text)}
      >
        Copy
      </button>
      <pre style={{ margin: 0 }}>{text}</pre>
    </div>
  );
}
