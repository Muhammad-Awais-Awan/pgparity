# rust-oracledb integration notes

Verified 26 December 2026 against crates.io and docs.rs.

| Item | Finding |
| --- | --- |
| Crate | [`oracledb`](https://crates.io/crates/oracledb) `26.0.0-beta.7` |
| Upstream | [oracle/rust-oracledb](https://github.com/oracle/rust-oracledb) |
| License | UPL-1.0 OR Apache-2.0 |
| MSRV | Rust 1.89 |
| Runtime | Pure Rust thin driver; no Oracle Instant Client |

## Capabilities used by pgparity

- Easy Connect strings and username/password auth
- SQL queries against `ALL_PROCEDURES`, `ALL_ARGUMENTS`, `ALL_SOURCE`
- PL/SQL anonymous blocks for procedure and function calls
- OUT / IN OUT binds via `ExecResult::out_bind_data()`
- REF CURSOR OUT binds via `DB_TYPE_CURSOR` and `Cursor` iteration
- `Connection::commit()` / `Connection::rollback()`
- Database error codes through `Error::db_error_code()`

## Beta gaps and adapter fallbacks

1. **Pre-release API.** rust-oracledb is beta. Pin `26.0.0-beta.7` and expect breaking changes.
2. **Collections.** The user guide documents `DbObject`, `NestedTable`, `Varray`, and `AssociativeArray`, but Appendix A still lists “SQL and PL/SQL types and collections” as unsupported. pgparity isolates Oracle access behind the `Engine` trait. Collection IN/OUT binds are attempted natively; if the driver rejects them, the adapter falls back to a JSON serialization query (`collection_json_fallback_sql`).
3. **Implicit result sets.** Unsupported. Routines that rely on `DBMS_SQL.RETURN_RESULT` need an explicit REF CURSOR OUT parameter.
4. **Scrollable cursors.** Unsupported. Diffs stream forward with `--max-cursor-rows`.
5. **REF CURSOR history.** OUT cursor binds landed in beta.3; beta.7 switched REF CURSORs to the full execute/fetch RPC for older databases and fixed CLOB/BLOB fetch from REF CURSORs.

The CLI still builds and all unit/integration tests pass without a live Oracle instance by using the offline demo engines that implement the same trait.
