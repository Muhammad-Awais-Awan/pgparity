SET search_path TO hr, public;

DROP TABLE IF EXISTS hr.p0_pay CASCADE;
DROP TABLE IF EXISTS hr.p0_swap CASCADE;
DROP TABLE IF EXISTS hr.p0_nopk CASCADE;
DROP TABLE IF EXISTS hr.p0_big CASCADE;
DROP TABLE IF EXISTS hr.p0_acct CASCADE;
DROP TABLE IF EXISTS hr.p0_audit CASCADE;
DROP TABLE IF EXISTS hr.p0_codes CASCADE;
DROP TABLE IF EXISTS hr.p0_events CASCADE;
DROP TABLE IF EXISTS hr.p0_cursor CASCADE;
DROP TABLE IF EXISTS hr.p0_batch CASCADE;
DROP TABLE IF EXISTS hr.p0_notes CASCADE;
DROP TABLE IF EXISTS hr.p0_lookup CASCADE;
DROP TABLE IF EXISTS hr.p0_multi CASCADE;

CREATE TABLE hr.p0_pay (id integer PRIMARY KEY, sal numeric, comm numeric);
INSERT INTO hr.p0_pay VALUES (1, 100, 10);

CREATE TABLE hr.p0_swap (id integer PRIMARY KEY, val varchar(10));
INSERT INTO hr.p0_swap VALUES (1, 'A');
INSERT INTO hr.p0_swap VALUES (2, 'B');

CREATE TABLE hr.p0_nopk (code varchar(10), qty numeric);
INSERT INTO hr.p0_nopk VALUES ('DUP', 1);
INSERT INTO hr.p0_nopk VALUES ('DUP', 1);

CREATE TABLE hr.p0_big (id integer PRIMARY KEY, flag integer);
INSERT INTO hr.p0_big (id, flag)
SELECT g, 0 FROM generate_series(1, 5001) AS g;

CREATE TABLE hr.p0_acct (id integer PRIMARY KEY, bal numeric);
INSERT INTO hr.p0_acct VALUES (1, 50);
CREATE TABLE hr.p0_audit (id integer, amt numeric, note varchar(40));

CREATE TABLE hr.p0_codes (code varchar(4), deptno integer);
INSERT INTO hr.p0_codes VALUES ('RD', 20);

CREATE TABLE hr.p0_events (id integer PRIMARY KEY, happened timestamp);
INSERT INTO hr.p0_events VALUES (1, '2020-01-02 09:15:00');

CREATE TABLE hr.p0_cursor (id integer, label varchar(10), sort_key numeric);
INSERT INTO hr.p0_cursor VALUES (1, 'HAS', 10);
INSERT INTO hr.p0_cursor VALUES (2, 'NONE', NULL);
INSERT INTO hr.p0_cursor VALUES (3, 'MID', 5);

CREATE TABLE hr.p0_batch (id integer PRIMARY KEY, amt numeric);
INSERT INTO hr.p0_batch VALUES (1, 7);

CREATE TABLE hr.p0_notes (id integer PRIMARY KEY, note varchar(40));
INSERT INTO hr.p0_notes VALUES (1, 'seed');

CREATE TABLE hr.p0_lookup (id integer PRIMARY KEY, label varchar(20));
INSERT INTO hr.p0_lookup VALUES (2, 'FOUND');

CREATE TABLE hr.p0_multi (grp integer, label varchar(20));
INSERT INTO hr.p0_multi VALUES (1, 'ONE');
INSERT INTO hr.p0_multi VALUES (1, 'TWO');

-- BUG: updates comm instead of sal.
CREATE OR REPLACE PROCEDURE hr.p0_wrong_column(p_id numeric, INOUT p_status varchar) AS $$
BEGIN
  UPDATE hr.p0_pay SET comm = comm + 10 WHERE id = 1;
  p_status := 'OK';
END;
$$ LANGUAGE plpgsql;

-- BUG: writes the swapped values onto the wrong ids.
CREATE OR REPLACE PROCEDURE hr.p0_swap_rows(INOUT p_status varchar) AS $$
BEGIN
  UPDATE hr.p0_swap SET val = 'X' WHERE id = 1;
  UPDATE hr.p0_swap SET val = 'Y' WHERE id = 2;
  p_status := 'OK';
END;
$$ LANGUAGE plpgsql;

-- BUG: updates every duplicate row.
CREATE OR REPLACE PROCEDURE hr.p0_nopk_mutate(INOUT p_status varchar) AS $$
BEGIN
  UPDATE hr.p0_nopk SET qty = 9 WHERE code = 'DUP';
  p_status := 'OK';
END;
$$ LANGUAGE plpgsql;

CREATE OR REPLACE PROCEDURE hr.p0_big_update(INOUT p_status varchar) AS $$
BEGIN
  UPDATE hr.p0_big SET flag = 1 WHERE id = 5001;
  p_status := 'OK';
END;
$$ LANGUAGE plpgsql;

CREATE OR REPLACE FUNCTION hr.p0_acct_audit() RETURNS trigger AS $$
BEGIN
  INSERT INTO hr.p0_audit(id, amt, note) VALUES (NEW.id, NEW.bal + 1, 'pg-audit');
  RETURN NEW;
END;
$$ LANGUAGE plpgsql;

CREATE TRIGGER p0_acct_audit
AFTER UPDATE ON hr.p0_acct
FOR EACH ROW EXECUTE FUNCTION hr.p0_acct_audit();

CREATE OR REPLACE PROCEDURE hr.p0_trigger_pay(p_id numeric, INOUT p_status varchar) AS $$
BEGIN
  UPDATE hr.p0_acct SET bal = bal + 5 WHERE id = 1;
  p_status := 'OK';
END;
$$ LANGUAGE plpgsql;

-- BUG: numeric return converted to text.
CREATE OR REPLACE FUNCTION hr.p0_amount_text() RETURNS varchar AS $$
BEGIN
  RETURN '10.00';
END;
$$ LANGUAGE plpgsql;

CREATE OR REPLACE PROCEDURE hr.p0_manager_lookup(INOUT p_manager_id numeric) AS $$
BEGIN
  p_manager_id := 200;
END;
$$ LANGUAGE plpgsql;

CREATE OR REPLACE PROCEDURE hr.p0_posted_date(INOUT p_posted_date varchar) AS $$
BEGIN
  p_posted_date := '2020-01-02 00:00:00';
END;
$$ LANGUAGE plpgsql;

CREATE OR REPLACE FUNCTION hr.p0_external_uuid() RETURNS varchar AS $$
BEGIN
  RETURN 'aaaaaaaa-bbbb-cccc-dddd-eeeeeeeeeeee';
END;
$$ LANGUAGE plpgsql;

-- BUG: '' is not treated as NULL.
CREATE OR REPLACE FUNCTION hr.p0_empty_label(p_label varchar) RETURNS varchar AS $$
BEGIN
  IF p_label IS NULL THEN
    RETURN 'MISSING';
  END IF;
  RETURN 'GOT:' || p_label;
END;
$$ LANGUAGE plpgsql;

CREATE OR REPLACE FUNCTION hr.p0_event_stamp(p_id numeric) RETURNS timestamp AS $$
DECLARE v timestamp;
BEGIN
  SELECT date_trunc('day', happened) INTO v FROM hr.p0_events WHERE id = 1;
  RETURN v;
END;
$$ LANGUAGE plpgsql;

CREATE OR REPLACE FUNCTION hr.p0_find_code(p_code varchar) RETURNS numeric AS $$
DECLARE v numeric;
BEGIN
  SELECT deptno INTO STRICT v FROM hr.p0_codes WHERE code = p_code;
  RETURN v;
END;
$$ LANGUAGE plpgsql;

-- BUG: PostgreSQL round() uses half-even.
CREATE OR REPLACE FUNCTION hr.p0_round_half() RETURNS numeric AS $$
BEGIN
  RETURN round(2.5::float8);
END;
$$ LANGUAGE plpgsql;

-- BUG: 0-based substr.
CREATE OR REPLACE FUNCTION hr.p0_substr_pos() RETURNS varchar AS $$
BEGIN
  RETURN substr('ABCDE', 0, 2);
END;
$$ LANGUAGE plpgsql;

-- BUG: CASE WHEN p_label = NULL never matches NULL.
CREATE OR REPLACE FUNCTION hr.p0_nvl_decode(p_label varchar) RETURNS varchar AS $$
BEGIN
  RETURN CASE WHEN p_label = NULL THEN 'WAS_NULL' ELSE p_label END;
END;
$$ LANGUAGE plpgsql;

CREATE OR REPLACE FUNCTION hr.p0_cursor_order()
RETURNS TABLE(id integer, label varchar, sort_key numeric) AS $$
BEGIN
  RETURN QUERY
    SELECT c.id, c.label, c.sort_key FROM hr.p0_cursor c
    ORDER BY c.sort_key NULLS FIRST, c.id;
END;
$$ LANGUAGE plpgsql;

CREATE OR REPLACE FUNCTION hr.p0_cursor_value()
RETURNS TABLE(id integer, label varchar) AS $$
BEGIN
  RETURN QUERY
    SELECT c.id, CASE WHEN c.id = 2 THEN 'CHANGED' ELSE c.label END
    FROM hr.p0_cursor c
    ORDER BY c.id;
END;
$$ LANGUAGE plpgsql;

CREATE OR REPLACE PROCEDURE hr.p0_commit_helper() AS $$
BEGIN
  UPDATE hr.p0_batch SET amt = amt + 1 WHERE id = 1;
  COMMIT;
END;
$$ LANGUAGE plpgsql;

CREATE OR REPLACE PROCEDURE hr.p0_post_batch(INOUT p_status varchar) AS $$
BEGIN
  CALL hr.p0_commit_helper();
  p_status := 'OK';
END;
$$ LANGUAGE plpgsql;

CREATE OR REPLACE PROCEDURE hr.p0_auto_helper() AS $$
BEGIN
  INSERT INTO hr.p0_notes(id, note) VALUES (99, 'auto');
  COMMIT;
END;
$$ LANGUAGE plpgsql;

CREATE OR REPLACE PROCEDURE hr.p0_audit_now(INOUT p_status varchar) AS $$
BEGIN
  CALL hr.p0_auto_helper();
  p_status := 'OK';
END;
$$ LANGUAGE plpgsql;

-- BUG: PostgreSQL writes a server-side file. Oracle only updates the note.
CREATE OR REPLACE PROCEDURE hr.p0_export_note(INOUT p_status varchar) AS $$
BEGIN
  UPDATE hr.p0_notes SET note = 'exported' WHERE id = 1;
  PERFORM pg_file_write('/tmp/p0_export_note.txt', 'exported', false);
  p_status := 'OK';
END;
$$ LANGUAGE plpgsql;

-- BUG: strips single quotes from the argument. The engine inlines PostgreSQL
-- literals and binds Oracle arguments, so a quoted input is the path that
-- exposes both the conversion bug and any literal-escaping failure.
CREATE OR REPLACE FUNCTION hr.p0_quote_echo(p_text varchar) RETURNS varchar AS $$
BEGIN
  RETURN replace(p_text, '''', '');
END;
$$ LANGUAGE plpgsql;

-- BUG: MM is month, not minutes.
CREATE OR REPLACE FUNCTION hr.p0_format_stamp() RETURNS varchar AS $$
BEGIN
  RETURN to_char(timestamp '2020-01-02 09:15:00', 'YYYY-MM-DD HH24:MM');
END;
$$ LANGUAGE plpgsql;

-- BUG: missing STRICT turns NO_DATA_FOUND into NULL.
CREATE OR REPLACE FUNCTION hr.p0_require_row(p_id numeric) RETURNS varchar AS $$
DECLARE v varchar(20);
BEGIN
  SELECT label INTO v FROM hr.p0_lookup WHERE id = p_id;
  RETURN v;
END;
$$ LANGUAGE plpgsql;

-- BUG: LIMIT 1 hides TOO_MANY_ROWS.
CREATE OR REPLACE FUNCTION hr.p0_one_match(p_grp numeric) RETURNS varchar AS $$
DECLARE v varchar(20);
BEGIN
  SELECT label INTO v FROM hr.p0_multi WHERE grp = 1 LIMIT 1;
  RETURN v;
END;
$$ LANGUAGE plpgsql;
