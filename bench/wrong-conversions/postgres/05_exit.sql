CREATE TABLE p0unsafe.p0_unsafe_log (id integer, note varchar(20));
INSERT INTO p0unsafe.p0_unsafe_log VALUES (1, 'seed');

CREATE OR REPLACE PROCEDURE p0unsafe.p0_unsafe_only(p_note varchar) AS $$
BEGIN
  INSERT INTO p0unsafe.p0_unsafe_log(id, note) VALUES (2, COALESCE(p_note, 'X'));
  COMMIT;
END;
$$ LANGUAGE plpgsql;

GRANT USAGE ON SCHEMA p0unsafe, p0empty TO hr;
GRANT SELECT, INSERT ON p0unsafe.p0_unsafe_log TO hr;
GRANT EXECUTE ON PROCEDURE p0unsafe.p0_unsafe_only(varchar) TO hr;
