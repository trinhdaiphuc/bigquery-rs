use super::*;
use super::s3::statement_type;
use serde_json::{Map, json};
use std::collections::BTreeMap;

fn s(v: &Value) -> &str {
    v.as_str().expect("string argument")
}

fn opt(v: &Value) -> Option<&str> {
    v.as_str()
}

fn strings(v: &Value) -> Vec<String> {
    serde_json::from_value(v.clone()).expect("string list argument")
}

fn params(v: &Value) -> QueryParameters {
    let p = QueryParameters::new(
        serde_json::from_value(v["parameters"].clone()).expect("parameters"),
        v["positional"].as_bool().unwrap_or(false).then_some("POSITIONAL"),
    );
    p.next_positional.set(v["nextPositional"].as_i64().unwrap_or(0) as i32);
    p
}

fn answers(callbacks: &Value, name: &Value) -> Option<Map<String, Value>> {
    callbacks.get(name.as_str()?)?.as_object().cloned()
}

fn lookup<T: serde::de::DeserializeOwned>(a: &Option<Map<String, Value>>, r: &TableRef) -> Option<T> {
    let v = a.as_ref()?.get(&format!("{}.{}", r.dataset_id, r.table_id))?;
    if v.is_null() {
        return None;
    }
    Some(serde_json::from_value(v.clone()).expect("callback answer"))
}

fn outcome<T: Serialize>(r: Res<T>) -> Value {
    match r {
        Ok(v) => json!({ "result": non_null(serde_json::to_value(v).expect("serializable result")) }),
        Err(e) => json!({ "error": { "status": e.status, "reason": e.reason, "message": e.message } }),
    }
}

// The Java recorder writes with Include.NON_NULL, which also drops null map values.
fn non_null(v: Value) -> Value {
    match v {
        Value::Object(m) => Value::Object(m.into_iter().filter(|(_, x)| !x.is_null()).map(|(k, x)| (k, non_null(x))).collect()),
        Value::Array(a) => Value::Array(a.into_iter().map(non_null).collect()),
        other => other,
    }
}

fn run(case: &Value) -> Option<Value> {
    let a = case["args"].as_array().expect("args");
    let cb = &case["callbacks"];
    let cols = |i: usize| answers(cb, &a[i]);
    let columns = |m: Option<Map<String, Value>>| move |r: &TableRef| lookup::<IndexSet<String>>(&m, r);
    let fields = |m: Option<Map<String, Value>>| move |r: &TableRef| lookup::<Vec<TableFieldSchema>>(&m, r);
    let describer = cb.get("describeTemporaryTable").cloned();
    let describe = move |query: &str, tables: &IndexSet<TableRef>, setup: &str| -> Option<Vec<TableFieldSchema>> {
        for ans in describer.as_ref()?.as_array()? {
            let hit = ans.get("querySql").is_none()
                || ans["querySql"] == query
                    && ans["setupSql"] == setup
                    && ans["tables"] == serde_json::to_value(sorted_refs(tables)).expect("tables");
            if hit {
                return serde_json::from_value(ans["result"].clone()).expect("describer answer");
            }
        }
        None
    };
    let sig = case["sig"].as_str()?;
    Some(match (case["fn"].as_str()?, sig) {
        ("translate", "String,String,String,QueryParameters") => {
            outcome(translate_4(s(&a[0]), s(&a[1]), opt(&a[2]), &params(&a[3])))
        }
        ("translate", "String,String,String,QueryParameters,Function") => {
            outcome(translate_5(s(&a[0]), s(&a[1]), opt(&a[2]), &params(&a[3]), &columns(cols(4))))
        }
        ("translate", "String,String,String,String,QueryParameters,Function") => outcome(translate_6(
            s(&a[0]),
            s(&a[1]),
            s(&a[2]),
            opt(&a[3]),
            &params(&a[4]),
            &columns(cols(5)),
        )),
        ("translate", "String,String,String,String,QueryParameters,Function,Function") => outcome(translate_7(
            s(&a[0]),
            s(&a[1]),
            s(&a[2]),
            opt(&a[3]),
            &params(&a[4]),
            &columns(cols(5)),
            &fields(cols(6)),
        )),
        ("translateDml", "String,String,String,QueryParameters") => {
            outcome(translate_dml_4(s(&a[0]), s(&a[1]), opt(&a[2]), &params(&a[3])))
        }
        ("translateDml", "String,String,String,QueryParameters,Function") => {
            outcome(translate_dml_5(s(&a[0]), s(&a[1]), opt(&a[2]), &params(&a[3]), &columns(cols(4))))
        }
        ("translateDml", "String,String,String,String,QueryParameters,Function") => outcome(translate_dml_6(
            s(&a[0]),
            s(&a[1]),
            s(&a[2]),
            opt(&a[3]),
            &params(&a[4]),
            &columns(cols(5)),
        )),
        ("translateScript", "String,String,String,QueryParameters") => {
            outcome(translate_script_4(s(&a[0]), s(&a[1]), opt(&a[2]), &params(&a[3])))
        }
        ("translateScript", "String,String,String,QueryParameters,Function") => {
            outcome(translate_script_5(s(&a[0]), s(&a[1]), opt(&a[2]), &params(&a[3]), &columns(cols(4))))
        }
        ("translateScript", "String,String,String,String,QueryParameters,Function,Function") => {
            outcome(translate_script_7(
                s(&a[0]),
                s(&a[1]),
                s(&a[2]),
                opt(&a[3]),
                &params(&a[4]),
                &columns(cols(5)),
                &fields(cols(6)),
            ))
        }
        ("translateScript", "String,String,String,String,QueryParameters,Function,Function,TemporaryTableDescriber") => {
            outcome(translate_script_8(
                s(&a[0]),
                s(&a[1]),
                s(&a[2]),
                opt(&a[3]),
                &params(&a[4]),
                &columns(cols(5)),
                &fields(cols(6)),
                &describe,
            ))
        }
        ("scriptFinalStatement", "String,String,String") => {
            outcome(script_final_statement_3(s(&a[0]), s(&a[1]), opt(&a[2])))
        }
        ("scriptFinalStatement", "String,String,String,String") => {
            outcome(script_final_statement_4(s(&a[0]), s(&a[1]), s(&a[2]), opt(&a[3])))
        }
        ("parseStatement", "String,String,String") => outcome(parse_statement_3(s(&a[0]), s(&a[1]), opt(&a[2]))),
        ("parseStatement", "String,String,String,String") => {
            outcome(parse_statement_4(s(&a[0]), s(&a[1]), s(&a[2]), opt(&a[3])))
        }
        ("multiStatementScript", "String") => outcome(multi_statement_script(s(&a[0]))),
        ("singleStatementScript", "String") => outcome(single_statement_script(s(&a[0]))),
        ("proceduralScript", "String") => outcome(procedural_script(s(&a[0]))),
        ("regexHasCaptureGroup", "String") => outcome(Ok(regex_has_capture_group(s(&a[0])))),
        ("statementType", "String") => outcome(statement_type(s(&a[0]))),
        ("temporaryTableDrop", "String") => outcome(temporary_table_drop(s(&a[0]))),
        ("temporaryTableDefinition", "String") => outcome(temporary_table_definition(s(&a[0]))),
        ("declaredTemporaryTable", "String") => outcome(declared_temporary_table(s(&a[0]))),
        ("sessionTableNames", "String") => outcome(session_table_names(s(&a[0])).map(sorted_strings)),
        ("temporaryTruncateTarget", "String,Collection") => {
            outcome(temporary_truncate_target(s(&a[0]), &strings(&a[1])))
        }
        ("temporaryDmlTarget", "String,Collection") => outcome(temporary_dml_target(s(&a[0]), &strings(&a[1]))),
        ("droppedTemporaryTable", "String,Collection") => {
            outcome(dropped_temporary_table_2(s(&a[0]), &strings(&a[1])))
        }
        ("validateProceduralStatement", "String,String,String,String,Collection,QueryParameters") => {
            outcome(validate_procedural_statement(
                s(&a[0]),
                s(&a[1]),
                s(&a[2]),
                opt(&a[3]),
                &strings(&a[4]),
                &params(&a[5]),
            ))
        }
        _ => return None,
    })
}

fn sorted_refs(tables: &IndexSet<TableRef>) -> Vec<Value> {
    let mut v: Vec<Value> = tables.iter().map(|t| serde_json::to_value(t).expect("table ref")).collect();
    v.sort_by_key(|x| x.to_string());
    v
}

fn sorted_strings(set: IndexSet<String>) -> Vec<String> {
    let mut v: Vec<String> = set.into_iter().collect();
    v.sort_by_key(|x| Value::from(x.as_str()).to_string());
    v
}

fn expected(case: &Value) -> Value {
    match case.get("error") {
        Some(e) => json!({ "error": { "status": e["status"], "reason": e["reason"], "message": e["message"] } }),
        None => json!({ "result": case["result"] }),
    }
}

fn check(path: &std::path::Path) {
    let text = std::fs::read_to_string(path).unwrap_or_else(|e| panic!("read {}: {e}", path.display()));
    let (mut pass, mut fail, mut unmapped) = (0, 0, BTreeMap::<String, usize>::new());
    let mut shown = 0;
    for (n, line) in text.lines().enumerate() {
        let case: Value = serde_json::from_str(line).unwrap_or_else(|e| panic!("line {}: {e}", n + 1));
        let Some(got) = run(&case) else {
            *unmapped.entry(format!("{}({})", case["fn"], case["sig"])).or_default() += 1;
            continue;
        };
        if got == expected(&case) {
            pass += 1;
            continue;
        }
        fail += 1;
        if shown < 20 {
            shown += 1;
            eprintln!("MISMATCH line {}: {}\n  want {}\n  got  {}", n + 1, case["args"][0], expected(&case), got);
        }
    }
    eprintln!("{}: {pass} pass, {fail} fail, unmapped {unmapped:?}", path.display());
    assert!(fail == 0 && unmapped.is_empty(), "{fail} mismatches, unmapped {unmapped:?}");
}

#[test]
fn golden_cases() {
    check(&std::path::Path::new(env!("CARGO_MANIFEST_DIR")).join("rust/spec/translator/cases.jsonl"));
}

#[test]
fn golden_private_corpus() {
    let Ok(path) = std::env::var("TRANSLATOR_GOLDEN_PRIVATE") else {
        return;
    };
    check(std::path::Path::new(&path));
}
