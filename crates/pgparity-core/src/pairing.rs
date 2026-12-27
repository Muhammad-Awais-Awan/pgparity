use crate::types::{MappingFile, MappingSource, Routine, RoutinePair};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::Path;

pub fn load_mapping(path: Option<&Path>) -> crate::error::Result<MappingFile> {
    let Some(path) = path else {
        return Ok(MappingFile { pairs: vec![] });
    };
    let text = fs::read_to_string(path)?;
    if path
        .extension()
        .and_then(|e| e.to_str())
        .map(|e| e.eq_ignore_ascii_case("toml"))
        .unwrap_or(false)
    {
        Ok(toml::from_str(&text)?)
    } else {
        Ok(serde_yaml::from_str(&text)?)
    }
}

pub fn pair_routines(
    oracle: &[Routine],
    postgres: &[Routine],
    mapping: &MappingFile,
) -> (Vec<RoutinePair>, Vec<String>, Vec<String>) {
    let mut used_pg: HashSet<String> = HashSet::new();
    let mut pairs = Vec::new();

    let pg_by_qual: HashMap<String, &Routine> = postgres
        .iter()
        .map(|r| (r.qualified_name().to_ascii_lowercase(), r))
        .collect();
    let pg_by_name: HashMap<String, Vec<&Routine>> = {
        let mut m: HashMap<String, Vec<&Routine>> = HashMap::new();
        for r in postgres {
            m.entry(r.name.to_ascii_lowercase()).or_default().push(r);
            m.entry(r.pairing_key()).or_default().push(r);
        }
        m
    };

    for ov in &mapping.pairs {
        let ora = oracle.iter().find(|r| {
            names_match(&r.qualified_name(), &ov.oracle) || names_match(&r.name, &ov.oracle)
        });
        let pg = postgres.iter().find(|r| {
            names_match(&r.qualified_name(), &ov.postgres) || names_match(&r.name, &ov.postgres)
        });
        if let (Some(ora), Some(pg)) = (ora, pg) {
            used_pg.insert(pg.qualified_name());
            pairs.push(make_pair(ora, pg, MappingSource::Override));
        }
    }

    let already: HashSet<String> = pairs.iter().map(|p| p.oracle.qualified_name()).collect();

    for ora in oracle {
        if already.contains(&ora.qualified_name()) {
            continue;
        }
        if ora.kind == crate::types::RoutineKind::Package {
            continue;
        }
        if let Some(pg) = find_match(ora, postgres, &pg_by_qual, &pg_by_name, &used_pg) {
            used_pg.insert(pg.0.qualified_name());
            pairs.push(make_pair(ora, pg.0, pg.1));
        }
    }

    let paired_ora: HashSet<String> = pairs.iter().map(|p| p.oracle.qualified_name()).collect();
    let unmatched_oracle = oracle
        .iter()
        .filter(|r| r.kind != crate::types::RoutineKind::Package)
        .filter(|r| !paired_ora.contains(&r.qualified_name()))
        .map(|r| r.qualified_name())
        .collect();
    let unmatched_postgres = postgres
        .iter()
        .filter(|r| !used_pg.contains(&r.qualified_name()))
        .map(|r| r.qualified_name())
        .collect();
    (pairs, unmatched_oracle, unmatched_postgres)
}

fn find_match<'a>(
    ora: &Routine,
    postgres: &'a [Routine],
    pg_by_qual: &HashMap<String, &'a Routine>,
    pg_by_name: &HashMap<String, Vec<&'a Routine>>,
    used: &HashSet<String>,
) -> Option<(&'a Routine, MappingSource)> {
    let exact = ora.qualified_name().to_ascii_lowercase();
    if let Some(pg) = pg_by_qual.get(&exact) {
        if !used.contains(&pg.qualified_name()) {
            return Some((*pg, MappingSource::Exact));
        }
    }
    if let Some(pkg) = &ora.package {
        let schema_qual = format!("{}.{}", pkg, ora.name).to_ascii_lowercase();
        if let Some(pg) = postgres
            .iter()
            .find(|p| p.schema.eq_ignore_ascii_case(pkg) && p.name.eq_ignore_ascii_case(&ora.name))
        {
            if !used.contains(&pg.qualified_name()) {
                return Some((pg, MappingSource::PackageSchema));
            }
        }
        let _ = schema_qual;
        let prefixed = format!("{}_{}", pkg, ora.name).to_ascii_lowercase();
        if let Some(cands) = pg_by_name.get(&prefixed) {
            if let Some(pg) = cands.iter().find(|p| !used.contains(&p.qualified_name())) {
                return Some((*pg, MappingSource::PackagePrefix));
            }
        }
    }
    if let Some(cands) = pg_by_name.get(&ora.name.to_ascii_lowercase()) {
        if let Some(pg) = cands.iter().find(|p| !used.contains(&p.qualified_name())) {
            return Some((*pg, MappingSource::Exact));
        }
    }
    None
}

fn names_match(a: &str, b: &str) -> bool {
    a.eq_ignore_ascii_case(b)
}

fn make_pair(ora: &Routine, pg: &Routine, source: MappingSource) -> RoutinePair {
    RoutinePair {
        id: format!("{}=>{}", ora.qualified_name(), pg.qualified_name()),
        oracle: ora.clone(),
        postgres: pg.clone(),
        mapping_source: source,
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::types::{Dialect, ParamMode, Parameter, RoutineKind};

    fn routine(schema: &str, package: Option<&str>, name: &str, dialect: Dialect) -> Routine {
        Routine {
            schema: schema.into(),
            package: package.map(|s| s.into()),
            name: name.into(),
            kind: RoutineKind::Procedure,
            parameters: vec![Parameter {
                name: "p_id".into(),
                position: 1,
                mode: ParamMode::In,
                data_type: "NUMBER".into(),
                data_length: None,
                precision: None,
                scale: None,
                default_value: None,
            }],
            source: "BEGIN NULL; END;".into(),
            return_type: None,
            dialect,
        }
    }

    #[test]
    fn pairs_package_to_schema_and_prefix() {
        let oracle = vec![
            routine("HR", Some("EMP_PKG"), "GET_COUNT", Dialect::Oracle),
            routine("HR", None, "GET_NAME", Dialect::Oracle),
        ];
        let postgres = vec![
            routine("emp_pkg", None, "get_count", Dialect::Postgres),
            routine("hr", None, "get_name", Dialect::Postgres),
        ];
        let (pairs, unmatched_o, _) =
            pair_routines(&oracle, &postgres, &MappingFile { pairs: vec![] });
        assert_eq!(pairs.len(), 2);
        assert!(unmatched_o.is_empty());
        assert_eq!(pairs[0].mapping_source, MappingSource::PackageSchema);
    }
}
