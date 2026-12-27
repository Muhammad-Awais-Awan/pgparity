CREATE SCHEMA hr;
SET search_path TO hr, public;

CREATE TABLE hr.departments (
  deptno integer PRIMARY KEY,
  dname  varchar(40) NOT NULL,
  loc    varchar(40),
  code   varchar(4)
);

CREATE TABLE hr.employees (
  empno     integer PRIMARY KEY,
  ename     varchar(40) NOT NULL,
  job       varchar(20),
  deptno    integer REFERENCES hr.departments(deptno),
  sal       numeric(10,2),
  comm      numeric(10,2),
  hire_date timestamp,
  email     varchar(80)
);

INSERT INTO hr.departments VALUES (10, 'ACCOUNTING', 'NEW YORK', 'ACCT');
INSERT INTO hr.departments VALUES (20, 'RESEARCH',   'DALLAS',   'RD');
INSERT INTO hr.departments VALUES (30, 'SALES',      'CHICAGO',  'SALE');

INSERT INTO hr.employees VALUES (7369, 'SMITH',  'CLERK',     20,  800, NULL, '1980-12-17 09:15:00', 'smith@examplecorp.com');
INSERT INTO hr.employees VALUES (7499, 'ALLEN',  'SALESMAN',  30, 1600,  300, '1981-02-20 14:30:00', '');
INSERT INTO hr.employees VALUES (7521, 'WARD',   'SALESMAN',  30, 1250,  500, '1981-02-22 08:00:00', NULL);
INSERT INTO hr.employees VALUES (7654, 'MARTIN', 'SALESMAN',  30, 1250, NULL, '1981-09-28 16:20:00', 'martin@examplecorp.com');
INSERT INTO hr.employees VALUES (7839, 'KING',   'PRESIDENT', 10, 5000, NULL, '1981-11-17 00:00:00', 'king@examplecorp.com');
INSERT INTO hr.employees VALUES (7902, 'FORD',   'ANALYST',   20, 3000, NULL, '1981-12-03 11:45:00', 'ford@examplecorp.com');
