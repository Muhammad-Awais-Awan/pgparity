ALTER SESSION SET CONTAINER = FREEPDB1;
ALTER SESSION SET CURRENT_SCHEMA = HR;

CREATE OR REPLACE FUNCTION get_employee_name(p_empno NUMBER) RETURN VARCHAR2 IS
  v VARCHAR2(40);
BEGIN
  SELECT ename INTO v FROM employees WHERE empno = p_empno;
  RETURN v;
END;
/

CREATE OR REPLACE FUNCTION normalize_email(p_email VARCHAR2) RETURN VARCHAR2 IS
BEGIN
  IF p_email IS NULL THEN
    RETURN 'MISSING';
  END IF;
  RETURN LOWER(p_email);
END;
/

CREATE OR REPLACE FUNCTION hire_stamp(p_empno NUMBER) RETURN DATE IS
  v DATE;
BEGIN
  SELECT hire_date INTO v FROM employees WHERE empno = p_empno;
  RETURN v;
END;
/

CREATE OR REPLACE FUNCTION round_commission(p_amount NUMBER) RETURN NUMBER IS
BEGIN
  RETURN ROUND(p_amount, 2);
END;
/

CREATE OR REPLACE FUNCTION find_dept_by_code(p_code CHAR) RETURN NUMBER IS
  v NUMBER;
BEGIN
  SELECT deptno INTO v FROM departments WHERE code = p_code;
  RETURN v;
END;
/

CREATE OR REPLACE PROCEDURE list_employees(p_deptno NUMBER, p_cursor OUT SYS_REFCURSOR) IS
BEGIN
  OPEN p_cursor FOR
    SELECT empno, ename, comm FROM employees WHERE deptno = p_deptno ORDER BY comm, empno;
END;
/

CREATE OR REPLACE PROCEDURE raise_salary(p_empno NUMBER, p_pct NUMBER, p_new_sal OUT NUMBER) IS
BEGIN
  UPDATE employees SET sal = sal * (1 + p_pct/100) WHERE empno = p_empno;
  SELECT sal INTO p_new_sal FROM employees WHERE empno = p_empno;
END;
/

CREATE OR REPLACE FUNCTION safe_divide(p_a NUMBER, p_b NUMBER) RETURN NUMBER IS
BEGIN
  RETURN p_a / p_b;
END;
/

CREATE OR REPLACE FUNCTION divide_or_null(p_a NUMBER, p_b NUMBER) RETURN NUMBER IS
BEGIN
  RETURN p_a / p_b;
EXCEPTION
  WHEN ZERO_DIVIDE THEN
    RETURN NULL;
END;
/

CREATE OR REPLACE PACKAGE emp_pkg AS
  FUNCTION get_count(p_deptno NUMBER) RETURN NUMBER;
END;
/
CREATE OR REPLACE PACKAGE BODY emp_pkg AS
  FUNCTION get_count(p_deptno NUMBER) RETURN NUMBER IS
    n NUMBER;
  BEGIN
    SELECT COUNT(*) INTO n FROM employees WHERE deptno = p_deptno;
    RETURN n;
  END;
END;
/

CREATE OR REPLACE PROCEDURE unsafe_commit_audit(p_note VARCHAR2) IS
BEGIN
  INSERT INTO employees(empno, ename, job, deptno, sal, hire_date)
  VALUES (9999, NVL(p_note, 'AUDIT'), 'CLERK', 10, 1, SYSDATE);
  COMMIT;
END;
/

CREATE OR REPLACE FUNCTION clock_now RETURN DATE IS
BEGIN
  RETURN SYSDATE;
END;
/
