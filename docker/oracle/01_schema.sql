-- Disposable HR sample schema for pgparity live benchmarks.
-- gvenzl/oracle-free already creates APP_USER=hr; scripts run as SYS.
ALTER SESSION SET CONTAINER = FREEPDB1;
ALTER SESSION SET CURRENT_SCHEMA = HR;
GRANT CREATE VIEW, CREATE PROCEDURE, CREATE TYPE, CREATE SYNONYM TO hr;

CREATE TABLE departments (
  deptno NUMBER(4) PRIMARY KEY,
  dname  VARCHAR2(40) NOT NULL,
  loc    VARCHAR2(40),
  code   CHAR(4)
);

CREATE TABLE employees (
  empno     NUMBER(6) PRIMARY KEY,
  ename     VARCHAR2(40) NOT NULL,
  job       VARCHAR2(20),
  deptno    NUMBER(4) REFERENCES departments(deptno),
  sal       NUMBER(10,2),
  comm      NUMBER(10,2),
  hire_date DATE,
  email     VARCHAR2(80)
);

INSERT INTO departments VALUES (10, 'ACCOUNTING', 'NEW YORK', 'ACCT');
INSERT INTO departments VALUES (20, 'RESEARCH',   'DALLAS',   'RD');
INSERT INTO departments VALUES (30, 'SALES',      'CHICAGO',  'SALE');

INSERT INTO employees VALUES (7369, 'SMITH',  'CLERK',     20,  800, NULL, TO_DATE('1980-12-17 09:15:00','YYYY-MM-DD HH24:MI:SS'), 'smith@examplecorp.com');
INSERT INTO employees VALUES (7499, 'ALLEN',  'SALESMAN',  30, 1600,  300, TO_DATE('1981-02-20 14:30:00','YYYY-MM-DD HH24:MI:SS'), '');
INSERT INTO employees VALUES (7521, 'WARD',   'SALESMAN',  30, 1250,  500, TO_DATE('1981-02-22 08:00:00','YYYY-MM-DD HH24:MI:SS'), NULL);
INSERT INTO employees VALUES (7654, 'MARTIN', 'SALESMAN',  30, 1250, NULL, TO_DATE('1981-09-28 16:20:00','YYYY-MM-DD HH24:MI:SS'), 'martin@examplecorp.com');
INSERT INTO employees VALUES (7839, 'KING',   'PRESIDENT', 10, 5000, NULL, TO_DATE('1981-11-17 00:00:00','YYYY-MM-DD HH24:MI:SS'), 'king@examplecorp.com');
INSERT INTO employees VALUES (7902, 'FORD',   'ANALYST',   20, 3000, NULL, TO_DATE('1981-12-03 11:45:00','YYYY-MM-DD HH24:MI:SS'), 'ford@examplecorp.com');
COMMIT;
