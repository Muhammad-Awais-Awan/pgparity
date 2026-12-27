-- Converted PL/pgSQL with a mix of clean conversions and silent semantic bugs.
SET search_path TO hr, public;

CREATE OR REPLACE FUNCTION hr.get_employee_name(p_empno numeric) RETURNS varchar AS $$
DECLARE v varchar(40);
BEGIN
  SELECT ename INTO STRICT v FROM hr.employees WHERE empno = p_empno;
  RETURN v;
END;
$$ LANGUAGE plpgsql;

-- BUG: PostgreSQL treats '' as distinct from NULL.
CREATE OR REPLACE FUNCTION hr.normalize_email(p_email varchar) RETURNS varchar AS $$
BEGIN
  IF p_email IS NULL THEN
    RETURN 'MISSING';
  END IF;
  RETURN LOWER(p_email);
END;
$$ LANGUAGE plpgsql;

-- BUG: DATE time-of-day dropped during conversion.
CREATE OR REPLACE FUNCTION hr.hire_stamp(p_empno numeric) RETURNS timestamp AS $$
DECLARE v timestamp;
BEGIN
  SELECT date_trunc('day', hire_date) INTO STRICT v FROM hr.employees WHERE empno = p_empno;
  RETURN v;
END;
$$ LANGUAGE plpgsql;

-- BUG: truncation instead of Oracle ROUND half-away-from-zero.
CREATE OR REPLACE FUNCTION hr.round_commission(p_amount numeric) RETURNS numeric AS $$
BEGIN
  RETURN trunc(p_amount, 2);
END;
$$ LANGUAGE plpgsql;

-- BUG: CHAR blank-padding semantics lost.
CREATE OR REPLACE FUNCTION hr.find_dept_by_code(p_code varchar) RETURNS numeric AS $$
DECLARE v numeric;
BEGIN
  SELECT deptno INTO STRICT v FROM hr.departments WHERE code = p_code;
  RETURN v;
END;
$$ LANGUAGE plpgsql;

-- BUG: PostgreSQL ORDER BY puts NULLs first.
CREATE OR REPLACE FUNCTION hr.list_employees(p_deptno numeric)
RETURNS TABLE(empno integer, ename varchar, comm numeric) AS $$
BEGIN
  RETURN QUERY
    SELECT e.empno, e.ename, e.comm
    FROM hr.employees e
    WHERE e.deptno = p_deptno
    ORDER BY e.comm NULLS FIRST, e.empno;
END;
$$ LANGUAGE plpgsql;

-- BUG: raise applied to COMM instead of SAL.
CREATE OR REPLACE PROCEDURE hr.raise_salary(p_empno numeric, p_pct numeric, INOUT p_new_sal numeric) AS $$
BEGIN
  UPDATE hr.employees SET comm = comm * (1 + p_pct/100) WHERE empno = p_empno AND comm IS NOT NULL;
  SELECT sal INTO STRICT p_new_sal FROM hr.employees WHERE empno = p_empno;
END;
$$ LANGUAGE plpgsql;

CREATE OR REPLACE FUNCTION hr.safe_divide(p_a numeric, p_b numeric) RETURNS numeric AS $$
BEGIN
  RETURN p_a / p_b;
END;
$$ LANGUAGE plpgsql;

-- BUG: ZERO_DIVIDE handler dropped.
CREATE OR REPLACE FUNCTION hr.divide_or_null(p_a numeric, p_b numeric) RETURNS numeric AS $$
BEGIN
  RETURN p_a / p_b;
END;
$$ LANGUAGE plpgsql;

CREATE SCHEMA emp_pkg;
CREATE OR REPLACE FUNCTION emp_pkg.get_count(p_deptno numeric) RETURNS numeric AS $$
DECLARE n numeric;
BEGIN
  SELECT COUNT(*) INTO n FROM hr.employees WHERE deptno = p_deptno;
  RETURN n;
END;
$$ LANGUAGE plpgsql;

CREATE OR REPLACE PROCEDURE hr.unsafe_commit_audit(p_note varchar) AS $$
BEGIN
  INSERT INTO hr.employees(empno, ename, job, deptno, sal, hire_date)
  VALUES (9999, COALESCE(p_note, 'AUDIT'), 'CLERK', 10, 1, now());
  COMMIT;
END;
$$ LANGUAGE plpgsql;

CREATE OR REPLACE FUNCTION hr.clock_now() RETURNS timestamp AS $$
BEGIN
  RETURN clock_timestamp();
END;
$$ LANGUAGE plpgsql;
