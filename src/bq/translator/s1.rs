use super::*;
use crate::bq::meta::{duck_type, quote_ident};

static SINGLE_OPERAND: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"^(?:[A-Za-z_][A-Za-z0-9_.]*|[-+]?[0-9]+(?:\.[0-9]+)?|'(?:[^']|'')*')$")
        .expect("valid regex")
});

// Java `$` also matches before one final line terminator.
static TRAILING_SEMICOLON: LazyLock<Regex> = LazyLock::new(|| {
    Regex::new(r"(;[ \t\n\x0B\f\r]*)((?:\r\n|[\n\r\u{85}\u{2028}\u{2029}])?)$")
        .expect("valid regex")
});

pub(crate) fn case_condition(expression: Option<&str>, branch: &CaseWhen) -> String {
    match expression {
        Some(expression) => format!(
            "{} = {}",
            case_grouped_operand(expression),
            case_grouped_operand(&branch.condition)
        ),
        None => branch.condition.clone(),
    }
}

pub(crate) fn case_grouped_operand(operand: &str) -> String {
    let trimmed = jtrim(operand);
    if SINGLE_OPERAND.is_match(trimmed) {
        trimmed.to_string()
    } else {
        format!("({trimmed})")
    }
}

#[derive(Debug, Clone)]
pub(crate) struct UnnestOffset {
    pub(crate) name: String,
    pub(crate) next_token: i32,
}

fn set_of(items: &[&'static str]) -> IndexSet<&'static str> {
    items.iter().copied().collect()
}

pub(crate) static CLAUSE_END_KEYWORDS: LazyLock<IndexSet<&'static str>> = LazyLock::new(|| {
    set_of(&[
        "WHERE",
        "GROUP",
        "HAVING",
        "QUALIFY",
        "WINDOW",
        "ORDER",
        "LIMIT",
        "OFFSET",
        "UNION",
        "INTERSECT",
        "EXCEPT",
        "SELECT",
    ])
});

pub(crate) static SCRIPT_STATEMENT_KEYWORDS: LazyLock<IndexSet<&'static str>> =
    LazyLock::new(|| {
        set_of(&[
            "DECLARE", "SET", "BEGIN", "IF", "WHILE", "LOOP", "REPEAT", "FOR", "CASE", "BREAK",
            "LEAVE", "CONTINUE", "ITERATE",
        ])
    });

pub(crate) static NON_ALIAS_KEYWORDS: LazyLock<IndexSet<&'static str>> = LazyLock::new(|| {
    set_of(&[
        "WHERE",
        "GROUP",
        "HAVING",
        "QUALIFY",
        "WINDOW",
        "ORDER",
        "LIMIT",
        "OFFSET",
        "UNION",
        "INTERSECT",
        "EXCEPT",
        "SELECT",
        "FROM",
        "JOIN",
        "INNER",
        "LEFT",
        "RIGHT",
        "FULL",
        "CROSS",
        "OUTER",
        "ON",
        "USING",
        "AS",
        "END",
        "AND",
        "OR",
        "NOT",
        "IS",
        "NULL",
        "IN",
        "LIKE",
        "BETWEEN",
        "CASE",
        "WHEN",
        "THEN",
        "ELSE",
        "TRUE",
        "FALSE",
        "DESC",
        "ASC",
        "WITH",
        "UNNEST",
        "TABLESAMPLE",
        "FOR",
        "ROWS",
        "RANGE",
        "OVER",
        "PARTITION",
        "BY",
        "NULLS",
        "FIRST",
        "LAST",
        "DISTINCT",
        "ALL",
        "INTERVAL",
        "LATERAL",
        "NATURAL",
        "PIVOT",
        "UNPIVOT",
    ])
});

pub(crate) static GOOGLESQL_RESERVED: LazyLock<IndexSet<&'static str>> = LazyLock::new(|| {
    set_of(&[
        "ALL",
        "AND",
        "ANY",
        "ARRAY",
        "AS",
        "ASC",
        "ASSERT_ROWS_MODIFIED",
        "AT",
        "BETWEEN",
        "BY",
        "CASE",
        "CAST",
        "COLLATE",
        "CONTAINS",
        "CREATE",
        "CROSS",
        "CUBE",
        "CURRENT",
        "DEFAULT",
        "DEFINE",
        "DESC",
        "DISTINCT",
        "ELSE",
        "END",
        "ENUM",
        "ESCAPE",
        "EXCEPT",
        "EXCLUDE",
        "EXISTS",
        "EXTRACT",
        "FALSE",
        "FETCH",
        "FOLLOWING",
        "FOR",
        "FROM",
        "FULL",
        "GRAPH_TABLE",
        "GROUP",
        "GROUPING",
        "GROUPS",
        "HASH",
        "HAVING",
        "IF",
        "IGNORE",
        "IN",
        "INNER",
        "INTERSECT",
        "INTERVAL",
        "INTO",
        "IS",
        "JOIN",
        "LATERAL",
        "LEFT",
        "LIKE",
        "LIMIT",
        "LOOKUP",
        "MERGE",
        "NATURAL",
        "NEW",
        "NO",
        "NOT",
        "NULL",
        "NULLS",
        "OF",
        "ON",
        "OR",
        "ORDER",
        "OUTER",
        "OVER",
        "PARTITION",
        "PRECEDING",
        "PROTO",
        "QUALIFY",
        "RANGE",
        "RECURSIVE",
        "RESPECT",
        "RIGHT",
        "ROLLUP",
        "ROWS",
        "SELECT",
        "SET",
        "SOME",
        "STRUCT",
        "TABLESAMPLE",
        "THEN",
        "TO",
        "TREAT",
        "TRUE",
        "UNBOUNDED",
        "UNION",
        "UNNEST",
        "USING",
        "WHEN",
        "WHERE",
        "WINDOW",
        "WITH",
        "WITHIN",
    ])
});

pub(crate) static CALLABLE_RESERVED_KEYWORDS: LazyLock<IndexSet<&'static str>> =
    LazyLock::new(|| {
        set_of(&[
            "ARRAY",
            "CAST",
            "COLLATE",
            "EXISTS",
            "EXTRACT",
            "GRAPH_TABLE",
            "GROUPING",
            "IF",
            "STRUCT",
            "TREAT",
        ])
    });

pub(crate) static SHIMMED_FUNCTIONS: LazyLock<IndexSet<&'static str>> = LazyLock::new(|| {
    set_of(&[
        "CAST",
        "SAFE_CAST",
        "EXTRACT",
        "STRUCT",
        "SAFE_DIVIDE",
        "IEEE_DIVIDE",
        "DIV",
        "IF",
        "COUNTIF",
        "CONCAT",
        "LOGICAL_AND",
        "LOGICAL_OR",
        "ARRAY_LENGTH",
        "ARRAY_REVERSE",
        "ARRAY_AGG",
        "ARRAY_CONCAT_AGG",
        "CONTAINS_SUBSTR",
        "FARM_FINGERPRINT",
        "APPROX_COUNT_DISTINCT",
        "BYTE_LENGTH",
        "TO_HEX",
        "MD5",
        "SHA1",
        "SHA256",
        "LENGTH",
        "RAND",
        "INITCAP",
        "ANY_VALUE",
        "GENERATE_ARRAY",
        "GENERATE_DATE_ARRAY",
        "GENERATE_TIMESTAMP_ARRAY",
        "SPLIT",
        "FORMAT",
        "APPROX_QUANTILES",
        "TO_JSON_STRING",
        "JSON_VALUE",
        "JSON_EXTRACT_SCALAR",
        "JSON_QUERY",
        "JSON_EXTRACT",
        "JSON_TYPE",
        "REGEXP_CONTAINS",
        "REGEXP_EXTRACT",
        "REGEXP_EXTRACT_ALL",
        "REGEXP_REPLACE",
        "CURRENT_TIMESTAMP",
        "CURRENT_DATE",
        "CURRENT_DATETIME",
        "UNIX_SECONDS",
        "UNIX_MILLIS",
        "UNIX_MICROS",
        "UNIX_DATE",
        "TIMESTAMP_SECONDS",
        "TIMESTAMP_MILLIS",
        "TIMESTAMP_MICROS",
        "TIMESTAMP_ADD",
        "DATETIME_ADD",
        "TIME_ADD",
        "TIMESTAMP_SUB",
        "DATETIME_SUB",
        "TIME_SUB",
        "DATE_ADD",
        "DATE_SUB",
        "TIMESTAMP_DIFF",
        "DATETIME_DIFF",
        "DATE_DIFF",
        "TIME_DIFF",
        "TIMESTAMP_TRUNC",
        "DATETIME_TRUNC",
        "DATE_TRUNC",
        "FORMAT_TIMESTAMP",
        "FORMAT_DATETIME",
        "FORMAT_DATE",
        "FORMAT_TIME",
        "PARSE_TIMESTAMP",
        "PARSE_DATETIME",
        "PARSE_DATE",
        "DATE",
        "DATETIME",
        "TIMESTAMP",
        "GENERATE_UUID",
        "ARRAY_SLICE",
        "LAST_DAY",
    ])
});

pub(crate) static DUCKDB_ONLY_RESERVED: LazyLock<IndexSet<&'static str>> = LazyLock::new(|| {
    set_of(&[
        "analyse",
        "analyze",
        "asymmetric",
        "both",
        "check",
        "column",
        "constraint",
        "deferrable",
        "describe",
        "do",
        "foreign",
        "initially",
        "lambda",
        "leading",
        "only",
        "pivot_longer",
        "pivot_wider",
        "placing",
        "primary",
        "references",
        "returning",
        "show",
        "summarize",
        "symmetric",
        "table",
        "trailing",
        "unique",
        "variadic",
        "anti",
        "asof",
        "authorization",
        "binary",
        "collation",
        "columns",
        "concurrently",
        "freeze",
        "generated",
        "glob",
        "ilike",
        "isnull",
        "map",
        "notnull",
        "overlaps",
        "positional",
        "semi",
        "similar",
        "unpack",
        "verbose",
        "bigint",
        "bit",
        "boolean",
        "char",
        "character",
        "dec",
        "float",
        "inout",
        "int",
        "integer",
        "national",
        "nchar",
        "none",
        "out",
        "precision",
        "real",
        "row",
        "setof",
        "smallint",
        "values",
        "varchar",
    ])
});

pub(crate) const TEMPORARY_TABLE_DATASET: &str = "#temporary";

impl<'a> Translator<'a> {
    pub(crate) fn session_dataset_project(&mut self) -> Option<String> {
        match &self.project_id {
            Some(p) if !jis_blank(p) => Some(p.clone()),
            _ => self.job_project_id.clone(),
        }
    }
}

pub(crate) fn translate_4(
    sql: &str,
    project_id: &str,
    default_dataset_id: Option<&str>,
    parameters: &QueryParameters,
) -> Res<Translation> {
    translate_5(sql, project_id, default_dataset_id, parameters, &no_columns)
}

pub(crate) fn translate_5(
    sql: &str,
    project_id: &str,
    default_dataset_id: Option<&str>,
    parameters: &QueryParameters,
    columns_of: &Fn1<'_, TableRef, IndexSet<String>>,
) -> Res<Translation> {
    translate_6(
        sql,
        project_id,
        project_id,
        default_dataset_id,
        parameters,
        columns_of,
    )
}

pub(crate) fn translate_6(
    sql: &str,
    project_id: &str,
    job_project_id: &str,
    default_dataset_id: Option<&str>,
    parameters: &QueryParameters,
    columns_of: &Fn1<'_, TableRef, IndexSet<String>>,
) -> Res<Translation> {
    translate_7(
        sql,
        project_id,
        job_project_id,
        default_dataset_id,
        parameters,
        columns_of,
        &no_fields,
    )
}

pub(crate) fn translate_7(
    sql: &str,
    project_id: &str,
    job_project_id: &str,
    default_dataset_id: Option<&str>,
    parameters: &QueryParameters,
    columns_of: &Fn1<'_, TableRef, IndexSet<String>>,
    fields_of: &Fn1<'_, TableRef, Vec<TableFieldSchema>>,
) -> Res<Translation> {
    let mut translator = Translator::new(
        Some(project_id),
        Some(job_project_id),
        default_dataset_id,
        parameters,
        IndexSet::new(),
    );
    translator.columns_of = columns_of;
    translator.fields_of = fields_of;
    translator.run(sql)
}

pub(crate) fn translate_statement(
    sql: &str,
    project_id: &str,
    job_project_id: &str,
    default_dataset_id: Option<&str>,
    parameters: &QueryParameters,
    temporary_tables: &[String],
) -> Res<Translation> {
    translate_with_temporary_tables_6(
        sql,
        project_id,
        job_project_id,
        default_dataset_id,
        parameters,
        &temporary_tables.iter().cloned().collect(),
    )
}

pub(crate) fn translate_with_temporary_tables_6(
    sql: &str,
    project_id: &str,
    job_project_id: &str,
    default_dataset_id: Option<&str>,
    parameters: &QueryParameters,
    temporary_tables: &IndexSet<String>,
) -> Res<Translation> {
    translate_with_temporary_tables_7(
        sql,
        project_id,
        job_project_id,
        default_dataset_id,
        parameters,
        temporary_tables,
        &no_columns,
    )
}

pub(crate) fn translate_with_temporary_tables_7(
    sql: &str,
    project_id: &str,
    job_project_id: &str,
    default_dataset_id: Option<&str>,
    parameters: &QueryParameters,
    temporary_tables: &IndexSet<String>,
    columns_of: &Fn1<'_, TableRef, IndexSet<String>>,
) -> Res<Translation> {
    translate_with_temporary_tables_8(
        sql,
        project_id,
        job_project_id,
        default_dataset_id,
        parameters,
        temporary_tables,
        columns_of,
        &no_fields,
    )
}

#[expect(clippy::too_many_arguments)]
pub(crate) fn translate_with_temporary_tables_8(
    sql: &str,
    project_id: &str,
    job_project_id: &str,
    default_dataset_id: Option<&str>,
    parameters: &QueryParameters,
    temporary_tables: &IndexSet<String>,
    columns_of: &Fn1<'_, TableRef, IndexSet<String>>,
    fields_of: &Fn1<'_, TableRef, Vec<TableFieldSchema>>,
) -> Res<Translation> {
    translate_with_temporary_tables_9(
        sql,
        project_id,
        job_project_id,
        default_dataset_id,
        parameters,
        temporary_tables,
        columns_of,
        fields_of,
        &IndexMap::new(),
    )
}

#[expect(clippy::too_many_arguments)]
pub(crate) fn translate_with_temporary_tables_9(
    sql: &str,
    project_id: &str,
    job_project_id: &str,
    default_dataset_id: Option<&str>,
    parameters: &QueryParameters,
    temporary_tables: &IndexSet<String>,
    columns_of: &Fn1<'_, TableRef, IndexSet<String>>,
    fields_of: &Fn1<'_, TableRef, Vec<TableFieldSchema>>,
    numeric_function_parameters: &IndexMap<String, Vec<bool>>,
) -> Res<Translation> {
    let mut translator = Translator::new(
        Some(project_id),
        Some(job_project_id),
        default_dataset_id,
        parameters,
        temporary_tables.clone(),
    );
    translator.columns_of = columns_of;
    translator.numeric_function_parameters = numeric_function_parameters.clone();
    translator.fields_of = fields_of;
    translator.run(sql)
}

pub(crate) fn translate_dml_with_temporary_tables_6(
    sql: &str,
    project_id: &str,
    job_project_id: &str,
    default_dataset_id: Option<&str>,
    parameters: &QueryParameters,
    temporary_tables: &IndexSet<String>,
) -> Res<Translation> {
    translate_dml_with_temporary_tables_7(
        sql,
        project_id,
        job_project_id,
        default_dataset_id,
        parameters,
        temporary_tables,
        &no_columns,
    )
}

pub(crate) fn translate_dml_with_temporary_tables_7(
    sql: &str,
    project_id: &str,
    job_project_id: &str,
    default_dataset_id: Option<&str>,
    parameters: &QueryParameters,
    temporary_tables: &IndexSet<String>,
    columns_of: &Fn1<'_, TableRef, IndexSet<String>>,
) -> Res<Translation> {
    translate_dml_with_temporary_tables_8(
        sql,
        project_id,
        job_project_id,
        default_dataset_id,
        parameters,
        temporary_tables,
        columns_of,
        &no_fields,
    )
}

#[expect(clippy::too_many_arguments)]
pub(crate) fn translate_dml_with_temporary_tables_8(
    sql: &str,
    project_id: &str,
    job_project_id: &str,
    default_dataset_id: Option<&str>,
    parameters: &QueryParameters,
    temporary_tables: &IndexSet<String>,
    columns_of: &Fn1<'_, TableRef, IndexSet<String>>,
    fields_of: &Fn1<'_, TableRef, Vec<TableFieldSchema>>,
) -> Res<Translation> {
    translate_dml_with_temporary_tables_9(
        sql,
        project_id,
        job_project_id,
        default_dataset_id,
        parameters,
        temporary_tables,
        columns_of,
        fields_of,
        &IndexMap::new(),
    )
}

#[expect(clippy::too_many_arguments)]
pub(crate) fn translate_dml_with_temporary_tables_9(
    sql: &str,
    project_id: &str,
    job_project_id: &str,
    default_dataset_id: Option<&str>,
    parameters: &QueryParameters,
    temporary_tables: &IndexSet<String>,
    columns_of: &Fn1<'_, TableRef, IndexSet<String>>,
    fields_of: &Fn1<'_, TableRef, Vec<TableFieldSchema>>,
    numeric_function_parameters: &IndexMap<String, Vec<bool>>,
) -> Res<Translation> {
    let mut translator = Translator::new(
        Some(project_id),
        Some(job_project_id),
        default_dataset_id,
        parameters,
        temporary_tables.clone(),
    );
    translator.columns_of = columns_of;
    translator.numeric_function_parameters = numeric_function_parameters.clone();
    translator.fields_of = fields_of;
    translator.run_dml(sql)
}

pub(crate) fn translate_script_4(
    sql: &str,
    project_id: &str,
    default_dataset_id: Option<&str>,
    parameters: &QueryParameters,
) -> Res<ScriptTranslation> {
    translate_script_6(
        sql,
        project_id,
        project_id,
        default_dataset_id,
        parameters,
        &no_columns,
    )
}

pub(crate) fn translate_script_5(
    sql: &str,
    project_id: &str,
    default_dataset_id: Option<&str>,
    parameters: &QueryParameters,
    columns_of: &Fn1<'_, TableRef, IndexSet<String>>,
) -> Res<ScriptTranslation> {
    translate_script_6(
        sql,
        project_id,
        project_id,
        default_dataset_id,
        parameters,
        columns_of,
    )
}

pub(crate) fn translate_script_5b(
    sql: &str,
    project_id: &str,
    job_project_id: &str,
    default_dataset_id: Option<&str>,
    parameters: &QueryParameters,
) -> Res<ScriptTranslation> {
    translate_script_6(
        sql,
        project_id,
        job_project_id,
        default_dataset_id,
        parameters,
        &no_columns,
    )
}

pub(crate) fn translate_script_6(
    sql: &str,
    project_id: &str,
    job_project_id: &str,
    default_dataset_id: Option<&str>,
    parameters: &QueryParameters,
    columns_of: &Fn1<'_, TableRef, IndexSet<String>>,
) -> Res<ScriptTranslation> {
    translate_script_7(
        sql,
        project_id,
        job_project_id,
        default_dataset_id,
        parameters,
        columns_of,
        &no_fields,
    )
}

pub(crate) fn translate_script_7(
    sql: &str,
    project_id: &str,
    job_project_id: &str,
    default_dataset_id: Option<&str>,
    parameters: &QueryParameters,
    columns_of: &Fn1<'_, TableRef, IndexSet<String>>,
    fields_of: &Fn1<'_, TableRef, Vec<TableFieldSchema>>,
) -> Res<ScriptTranslation> {
    translate_script_8(
        sql,
        project_id,
        job_project_id,
        default_dataset_id,
        parameters,
        columns_of,
        fields_of,
        &|_: &str, _: &IndexSet<TableRef>, _: &str| None,
    )
}

#[expect(clippy::too_many_arguments)]
pub(crate) fn translate_script_8(
    sql: &str,
    project_id: &str,
    job_project_id: &str,
    default_dataset_id: Option<&str>,
    parameters: &QueryParameters,
    columns_of: &Fn1<'_, TableRef, IndexSet<String>>,
    fields_of: &Fn1<'_, TableRef, Vec<TableFieldSchema>>,
    describe_temporary_table: &TemporaryTableDescriber<'_>,
) -> Res<ScriptTranslation> {
    let statements = split_script(Some(sql))?;
    if statements.is_empty() {
        return Err(invalid_query("Syntax error: Unexpected end of script"));
    }
    let mut tables: IndexSet<TableRef> = IndexSet::new();
    let mut information_schema: IndexSet<InfoRef> = IndexSet::new();
    let mut temporary_tables: IndexSet<String> = IndexSet::new();
    let mut temporary_functions: IndexSet<String> = IndexSet::new();
    let mut numeric_function_parameters: IndexMap<String, Vec<bool>> = IndexMap::new();
    let mut setup = String::new();
    let temporary_table_fields: RefCell<IndexMap<String, Vec<TableFieldSchema>>> =
        RefCell::new(IndexMap::new());
    let script_fields = |r: &TableRef| -> Option<Vec<TableFieldSchema>> {
        if r.dataset_id == TEMPORARY_TABLE_DATASET {
            temporary_table_fields.borrow().get(&r.table_id).cloned()
        } else {
            (fields_of)(r)
        }
    };
    let mut needs_unicode_case_fold = false;
    for (i, statement) in statements.iter().enumerate() {
        let last = i == statements.len() - 1;
        if temporary_function(statement)? {
            if last {
                return Err(invalid_query(
                    "A script must end with a query or DML statement.",
                ));
            }
            let definition = temporary_function_definition(statement)?
                .expect("a temporary function has a definition");
            if !temporary_functions.insert(jlower(&definition.name)) {
                return Err(invalid_query(format!(
                    "SQL functions with the same name but different signatures are currently unsupported; found {}",
                    definition.name
                )));
            }
            numeric_function_parameters.insert(
                jlower(&definition.name),
                numeric_parameter_positions(statement)?,
            );
            let macro_ = translate_temporary_function_9(
                statement,
                project_id,
                job_project_id,
                default_dataset_id,
                parameters,
                &temporary_tables,
                &temporary_functions,
                &numeric_function_parameters,
                &script_fields,
            )?;
            setup.push_str(&macro_.sql);
            setup.push_str(";\n");
            tables.extend(macro_.tables);
            information_schema.extend(macro_.information_schema);
            needs_unicode_case_fold |= macro_.needs_unicode_case_fold;
            continue;
        }
        if temporary_table(statement)? {
            if last {
                return Err(invalid_query(
                    "A script must end with a query or DML statement.",
                ));
            }
            let temporary = translate_temporary_table_9(
                statement,
                project_id,
                job_project_id,
                default_dataset_id,
                parameters,
                &temporary_tables,
                columns_of,
                &script_fields,
                &numeric_function_parameters,
            )?;
            let table = &temporary.translation;
            let setup_before = setup.clone();
            setup.push_str(&table.sql);
            setup.push_str(";\n");
            tables.extend(table.tables.iter().cloned());
            information_schema.extend(table.information_schema.iter().cloned());
            needs_unicode_case_fold |= table.needs_unicode_case_fold;
            temporary_tables.insert(temporary.name.clone());
            temporary_table_fields
                .borrow_mut()
                .shift_remove(&temporary.name);
            let temporary_fields = if !temporary.declared_fields.is_empty() {
                Some(temporary.declared_fields.clone())
            } else {
                match &temporary.query_sql {
                    None => None,
                    Some(query_sql) => {
                        (describe_temporary_table)(query_sql, &tables, &setup_before)
                    }
                }
            };
            if let Some(temporary_fields) = temporary_fields {
                temporary_table_fields
                    .borrow_mut()
                    .insert(temporary.name.clone(), temporary_fields);
            }
            continue;
        }
        if let Some(dropped) = dropped_temporary_table_2b(statement, &temporary_tables)? {
            if last {
                return Err(invalid_query(
                    "A script must end with a query or DML statement.",
                ));
            }
            setup.push_str("DROP TABLE ");
            setup.push_str(&quote_ident(&dropped));
            setup.push_str(";\n");
            temporary_tables.shift_remove(&dropped);
            temporary_table_fields.borrow_mut().shift_remove(&dropped);
            continue;
        }
        if !last {
            let temporary_target = temporary_dml_target(statement, &temporary_tables.iter().cloned().collect::<Vec<_>>())?;
            if temporary_target.is_some() {
                let mutation = translate_dml_with_temporary_tables_9(
                    statement,
                    project_id,
                    job_project_id,
                    default_dataset_id,
                    parameters,
                    &temporary_tables,
                    columns_of,
                    &script_fields,
                    &numeric_function_parameters,
                )?;
                setup.push_str(&mutation.sql);
                setup.push_str(";\n");
                tables.extend(mutation.tables);
                information_schema.extend(mutation.information_schema);
                needs_unicode_case_fold |= mutation.needs_unicode_case_fold;
                continue;
            }
            let intermediate =
                parse_statement_4(statement, project_id, job_project_id, default_dataset_id)?;
            if intermediate.kind != StatementKind::Query {
                return Err(invalid_query(
                    "An intermediate script statement must be CREATE TEMP FUNCTION, CREATE TEMP TABLE, DROP TABLE for a temporary table, or a query. Intermediate persistent DML and DDL are not supported by the floci BigQuery emulator yet.",
                ));
            }
            let query = translate_with_temporary_tables_9(
                statement,
                project_id,
                job_project_id,
                default_dataset_id,
                parameters,
                &temporary_tables,
                columns_of,
                &script_fields,
                &numeric_function_parameters,
            )?;
            setup.push_str(&query.sql);
            setup.push_str(";\n");
            tables.extend(query.tables);
            information_schema.extend(query.information_schema);
            needs_unicode_case_fold |= query.needs_unicode_case_fold;
            continue;
        }
        let temporary_target = temporary_dml_target(statement, &temporary_tables.iter().cloned().collect::<Vec<_>>())?;
        let final_statement = parse_statement_5(
            statement,
            project_id,
            job_project_id,
            if temporary_target.is_some() {
                Some("_floci_temporary")
            } else {
                default_dataset_id
            },
            &temporary_tables.iter().cloned().collect::<Vec<_>>(),
        )?;
        let query = if final_statement.is_dml() {
            translate_dml_with_temporary_tables_9(
                statement,
                project_id,
                job_project_id,
                default_dataset_id,
                parameters,
                &temporary_tables,
                columns_of,
                &script_fields,
                &numeric_function_parameters,
            )?
        } else {
            translate_with_temporary_tables_9(
                statement,
                project_id,
                job_project_id,
                default_dataset_id,
                parameters,
                &temporary_tables,
                columns_of,
                &script_fields,
                &numeric_function_parameters,
            )?
        };
        return Ok(ScriptTranslation {
            tables: tables_with(&tables, &query.tables),
            information_schema: information_schema_with(
                &information_schema,
                &query.information_schema,
            ),
            needs_unicode_case_fold: needs_unicode_case_fold || query.needs_unicode_case_fold,
            sql: query.sql,
            setup_sql: setup,
            duplicate_output_names: query.duplicate_output_names,
            final_statement: Some(final_statement),
            missing_struct_fields: query.missing_struct_fields,
            order_by_field_paths: query.order_by_field_paths,
            order_by_types: query.order_by_types,
        });
    }
    Err(invalid_query(
        "A script must end with a query or DML statement.",
    ))
}

pub(crate) fn script_final_statement_3(
    sql: &str,
    project_id: &str,
    default_dataset_id: Option<&str>,
) -> Res<Statement> {
    script_final_statement_4(sql, project_id, project_id, default_dataset_id)
}

pub(crate) fn script_final_statement_4(
    sql: &str,
    project_id: &str,
    job_project_id: &str,
    default_dataset_id: Option<&str>,
) -> Res<Statement> {
    let statements = split_script(Some(sql))?;
    let Some(last) = statements.last() else {
        return Err(invalid_query("Syntax error: Unexpected end of script"));
    };
    parse_statement_4(last, project_id, job_project_id, default_dataset_id)
}

pub(crate) fn single_statement_script(sql: &str) -> Res<bool> {
    let statements = split_script(Some(sql))?;
    if statements.len() != 1 {
        return Ok(false);
    }
    let tokens = significant_1(&Lexer::new(&statements[0]).tokenize()?);
    Ok(!tokens.is_empty()
        && SCRIPT_STATEMENT_KEYWORDS
            .iter()
            .any(|k| tokens[0].is_keyword(k)))
}

pub(crate) fn multi_statement_script(sql: &str) -> Res<bool> {
    let statements = split_script(Some(sql))?;
    if statements.len() <= 1 {
        return Ok(false);
    }
    for statement in &statements[..statements.len() - 1] {
        if !temporary_function(statement)? {
            return Ok(true);
        }
    }
    let final_tokens = significant_1(&Lexer::new(&statements[statements.len() - 1]).tokenize()?);
    Ok(final_tokens.is_empty()
        || !(final_tokens[0].is_keyword("SELECT")
            || final_tokens[0].is_keyword("WITH")
            || final_tokens[0].is_punct("(")))
}

pub(crate) fn procedural_script(sql: &str) -> Res<ProceduralScript> {
    let mut parser = ScriptParser::new(sql)?;
    Ok(ProceduralScript {
        items: parser.parse_block(false)?,
    })
}

#[derive(Debug, Clone)]
pub(crate) struct ScriptParser {
    tokens: Vec<Tok>,
    at: i32,
    block_depth: i32,
}

impl ScriptParser {
    pub(crate) fn new(sql: &str) -> Res<Self> {
        Ok(Self {
            tokens: Lexer::new(sql).tokenize()?,
            at: 0,
            block_depth: 0,
        })
    }

    fn size(&self) -> i32 {
        self.tokens.len() as i32
    }

    fn tok(&self, index: i32) -> &Tok {
        &self.tokens[index as usize]
    }

    fn next_tok(&mut self) -> Tok {
        let token = self.tok(self.at).clone();
        self.at += 1;
        token
    }

    pub(crate) fn parse_block(&mut self, stop_at_control: bool) -> Res<Vec<ScriptItem>> {
        self.block_depth += 1;
        if self.block_depth > 51 {
            self.block_depth -= 1;
            return Err(invalid_query(
                "Procedural scripts may not nest blocks and conditionals more than 50 levels.",
            ));
        }
        let result = self.parse_block_contents(stop_at_control);
        self.block_depth -= 1;
        result
    }

    fn parse_block_contents(&mut self, stop_at_control: bool) -> Res<Vec<ScriptItem>> {
        let mut items = Vec::new();
        loop {
            self.skip_trivia();
            if self.at >= self.size() || stop_at_control && self.control_at(self.at) {
                return Ok(items);
            }
            if self.tok(self.at).is_punct(";") {
                return Err(invalid_query(
                    "Empty statements are not allowed in a multi-statement query.",
                ));
            }
            let label = self.consume_label();
            if self.tok(self.at).is_keyword("IF") {
                if label.is_some() {
                    return Err(invalid_query(
                        "Labels are supported only on BEGIN blocks and loops.",
                    ));
                }
                items.push(self.parse_if()?);
                continue;
            }
            if self.tok(self.at).is_keyword("CASE") {
                if label.is_some() {
                    return Err(invalid_query(
                        "Labels are supported only on BEGIN blocks and loops.",
                    ));
                }
                items.push(self.parse_case()?);
                continue;
            }
            if self.tok(self.at).is_keyword("BEGIN") {
                items.push(self.parse_begin(label.as_deref())?);
                continue;
            }
            if self.tok(self.at).is_keyword("WHILE") {
                items.push(self.parse_while(label.as_deref())?);
                continue;
            }
            if self.tok(self.at).is_keyword("LOOP") {
                items.push(self.parse_loop(label.as_deref())?);
                continue;
            }
            if self.tok(self.at).is_keyword("REPEAT") {
                items.push(self.parse_repeat(label.as_deref())?);
                continue;
            }
            if self.tok(self.at).is_keyword("FOR") {
                items.push(self.parse_for(label.as_deref())?);
                continue;
            }
            if label.is_some() {
                return Err(invalid_query("A label must precede a BEGIN block or loop."));
            }
            let current = self.tok(self.at);
            if current.is_keyword("BREAK")
                || current.is_keyword("LEAVE")
                || current.is_keyword("CONTINUE")
                || current.is_keyword("ITERATE")
            {
                items.push(self.parse_loop_control()?);
                continue;
            }
            let start = self.at;
            let mut depth = 0;
            while self.at < self.size() {
                let token = self.next_tok();
                if token.is_punct("(") {
                    depth += 1;
                } else if token.is_punct(")") {
                    depth -= 1;
                } else if token.is_punct(";") && depth == 0 {
                    break;
                }
            }
            let text = text_3(&self.tokens, start, self.at);
            let statement = jtrim(&TRAILING_SEMICOLON.replacen(&text, 1, "${2}")).to_string();
            if !statement.is_empty() {
                items.push(ScriptItem::SqlItem { sql: statement });
            }
        }
    }

    fn parse_for(&mut self, label: Option<&str>) -> Res<ScriptItem> {
        self.at += 1;
        self.skip_trivia();
        if self.at >= self.size() || self.tok(self.at).kind != Kind::Ident {
            return Err(invalid_query("FOR loop requires a loop variable."));
        }
        let variable = self.next_tok().text.clone();
        self.skip_trivia();
        if self.at >= self.size() || !self.tok(self.at).is_keyword("IN") {
            return Err(invalid_query("FOR loop requires IN."));
        }
        self.at += 1;
        self.skip_trivia();
        if self.at >= self.size() || !self.tok(self.at).is_punct("(") {
            return Err(invalid_query(
                "FOR loop requires a parenthesized table expression.",
            ));
        }
        self.at += 1;
        let query_start = self.at;
        let mut depth = 1;
        while self.at < self.size() && depth > 0 {
            if self.tok(self.at).is_punct("(") {
                depth += 1;
            } else if self.tok(self.at).is_punct(")") {
                depth -= 1;
            }
            self.at += 1;
        }
        if depth != 0 {
            return Err(invalid_query(
                "FOR loop table expression is missing a closing parenthesis.",
            ));
        }
        let query = jtrim(&text_3(&self.tokens, query_start, self.at - 1)).to_string();
        let do_index = self.find_control("DO")?;
        self.at = do_index + 1;
        let items = self.parse_block(true)?;
        self.skip_trivia();
        if self.at >= self.size() || !self.tok(self.at).is_keyword("END") {
            return Err(invalid_query("FOR loop requires END FOR."));
        }
        self.at += 1;
        self.skip_trivia();
        if self.at >= self.size() || !self.tok(self.at).is_keyword("FOR") {
            return Err(invalid_query("END must be followed by FOR."));
        }
        self.at += 1;
        self.consume_closing_label(label, "FOR")?;
        self.consume_optional_semicolon();
        Ok(ScriptItem::ForBlock {
            label: label.map(str::to_string),
            variable,
            query,
            items,
        })
    }

    fn parse_loop(&mut self, label: Option<&str>) -> Res<ScriptItem> {
        self.at += 1;
        let items = self.parse_block(true)?;
        self.skip_trivia();
        if self.at >= self.size() || !self.tok(self.at).is_keyword("END") {
            return Err(invalid_query("LOOP requires END LOOP."));
        }
        self.at += 1;
        self.skip_trivia();
        if self.at >= self.size() || !self.tok(self.at).is_keyword("LOOP") {
            return Err(invalid_query("END must be followed by LOOP."));
        }
        self.at += 1;
        self.consume_closing_label(label, "LOOP")?;
        self.consume_optional_semicolon();
        Ok(ScriptItem::LoopBlock {
            label: label.map(str::to_string),
            items,
        })
    }

    fn parse_repeat(&mut self, label: Option<&str>) -> Res<ScriptItem> {
        self.at += 1;
        let items = self.parse_block(true)?;
        self.skip_trivia();
        if self.at >= self.size() || !self.tok(self.at).is_keyword("UNTIL") {
            return Err(invalid_query("REPEAT loop requires UNTIL."));
        }
        self.at += 1;
        let condition_start = self.at;
        let mut depth = 0;
        let mut case_depth = 0;
        while self.at < self.size() {
            let token = self.tok(self.at);
            if token.is_punct("(") {
                depth += 1;
            } else if token.is_punct(")") {
                depth -= 1;
            } else if token.is_keyword("CASE") {
                case_depth += 1;
            } else if token.is_keyword("END") && case_depth > 0 {
                case_depth -= 1;
            } else if depth == 0 && case_depth == 0 && token.is_keyword("END") {
                break;
            }
            self.at += 1;
        }
        let condition = jtrim(&text_3(&self.tokens, condition_start, self.at)).to_string();
        self.skip_trivia();
        if self.at >= self.size() || !self.tok(self.at).is_keyword("END") {
            return Err(invalid_query("REPEAT loop requires END REPEAT."));
        }
        self.at += 1;
        self.skip_trivia();
        if self.at >= self.size() || !self.tok(self.at).is_keyword("REPEAT") {
            return Err(invalid_query("END must be followed by REPEAT."));
        }
        self.at += 1;
        self.consume_closing_label(label, "REPEAT")?;
        self.consume_optional_semicolon();
        Ok(ScriptItem::RepeatBlock {
            label: label.map(str::to_string),
            condition,
            items,
        })
    }

    fn consume_label(&mut self) -> Option<String> {
        if self.at >= self.size()
            || (self.tok(self.at).kind != Kind::Ident && self.tok(self.at).kind != Kind::Qident)
        {
            return None;
        }
        let colon = self.next_significant(self.at + 1);
        if colon < 0 || !self.tok(colon).is_punct(":") {
            return None;
        }
        let label = Self::identifier(self.tok(self.at));
        self.at = colon + 1;
        self.skip_trivia();
        Some(label)
    }

    fn next_significant(&mut self, from: i32) -> i32 {
        for index in from..self.size() {
            if self.tok(index).kind != Kind::Space {
                return index;
            }
        }
        -1
    }

    fn consume_closing_label(&mut self, opening_label: Option<&str>, construct: &str) -> Res<()> {
        self.skip_trivia();
        if self.at >= self.size()
            || (self.tok(self.at).kind != Kind::Ident && self.tok(self.at).kind != Kind::Qident)
        {
            return Ok(());
        }
        let closing_label = Self::identifier(&self.next_tok());
        if opening_label.is_none_or(|opening| !equals_ignore_case(opening, &closing_label)) {
            return Err(invalid_query(format!(
                "Closing {construct} label does not match its opening label."
            )));
        }
        self.skip_trivia();
        Ok(())
    }

    fn identifier(token: &Tok) -> String {
        if token.kind == Kind::Qident {
            token.val().to_string()
        } else {
            token.text.clone()
        }
    }

    fn consume_optional_semicolon(&mut self) {
        self.skip_trivia();
        if self.at < self.size() && self.tok(self.at).is_punct(";") {
            self.at += 1;
        }
    }

    fn parse_loop_control(&mut self) -> Res<ScriptItem> {
        let continue_loop =
            self.tok(self.at).is_keyword("CONTINUE") || self.tok(self.at).is_keyword("ITERATE");
        let keyword = self.next_tok().upper();
        self.skip_trivia();
        let mut label = None;
        if self.at < self.size() && self.starts_label() {
            label = Some(Self::identifier(&self.next_tok()));
            self.skip_trivia();
        }
        if self.at < self.size() && self.tok(self.at).is_punct(";") {
            self.at += 1;
        } else if self.at < self.size() {
            return Err(invalid_query(format!(
                "{keyword} statement requires a semicolon."
            )));
        }
        Ok(ScriptItem::LoopControl {
            continue_loop,
            label,
        })
    }

    fn starts_label(&mut self) -> bool {
        let token = self.tok(self.at);
        if token.kind == Kind::Qident {
            return true;
        }
        token.kind == Kind::Ident
            && !token.is_keyword("END")
            && !token.is_keyword("ELSE")
            && !token.is_keyword("ELSEIF")
            && !token.is_keyword("WHEN")
    }

    fn parse_while(&mut self, label: Option<&str>) -> Res<ScriptItem> {
        let while_index = self.at;
        self.at += 1;
        let do_index = self.find_control("DO")?;
        let condition = jtrim(&text_3(&self.tokens, while_index + 1, do_index)).to_string();
        self.at = do_index + 1;
        let items = self.parse_block(true)?;
        self.skip_trivia();
        if self.at >= self.size() || !self.tok(self.at).is_keyword("END") {
            return Err(invalid_query("WHILE loop requires END WHILE."));
        }
        self.at += 1;
        self.skip_trivia();
        if self.at >= self.size() || !self.tok(self.at).is_keyword("WHILE") {
            return Err(invalid_query(
                "END must be followed by WHILE in a procedural WHILE loop.",
            ));
        }
        self.at += 1;
        self.skip_trivia();
        self.consume_closing_label(label, "WHILE")?;
        self.consume_optional_semicolon();
        Ok(ScriptItem::WhileBlock {
            label: label.map(str::to_string),
            condition,
            items,
        })
    }

    fn parse_begin(&mut self, label: Option<&str>) -> Res<ScriptItem> {
        self.at += 1;
        self.skip_trivia();
        if self.at < self.size() && self.tok(self.at).is_keyword("TRANSACTION") {
            return Err(invalid_query(
                "Transactions are not supported in procedural scripts.",
            ));
        }
        let items = self.parse_block(true)?;
        self.skip_trivia();
        if self.at >= self.size() || !self.tok(self.at).is_keyword("END") {
            return Err(invalid_query("BEGIN block requires END."));
        }
        self.at += 1;
        self.skip_trivia();
        self.consume_closing_label(label, "BEGIN")?;
        self.consume_optional_semicolon();
        Ok(ScriptItem::BeginBlock {
            label: label.map(str::to_string),
            items,
        })
    }

    fn parse_case(&mut self) -> Res<ScriptItem> {
        self.at += 1;
        self.skip_trivia();
        let mut expression = None;
        if self.at >= self.size() {
            return Err(invalid_query(
                "CASE statement requires at least one WHEN clause.",
            ));
        }
        if !self.tok(self.at).is_keyword("WHEN") {
            let first_when = self.find_control("WHEN")?;
            expression = Some(jtrim(&text_3(&self.tokens, self.at, first_when)).to_string());
            self.at = first_when;
        }
        let mut branches = Vec::new();
        while self.at < self.size() && self.tok(self.at).is_keyword("WHEN") {
            let when_index = self.at;
            self.at += 1;
            let then_index = self.find_control("THEN")?;
            let condition = jtrim(&text_3(&self.tokens, when_index + 1, then_index)).to_string();
            self.at = then_index + 1;
            branches.push(CaseWhen {
                condition,
                items: self.parse_block(true)?,
            });
            self.skip_trivia();
        }
        let mut otherwise = vec![];
        if self.at < self.size() && self.tok(self.at).is_keyword("ELSE") {
            self.at += 1;
            otherwise = self.parse_block(true)?;
            self.skip_trivia();
        }
        if self.at >= self.size() || !self.tok(self.at).is_keyword("END") {
            return Err(invalid_query("CASE statement requires END CASE."));
        }
        self.at += 1;
        self.skip_trivia();
        if self.at >= self.size() || !self.tok(self.at).is_keyword("CASE") {
            return Err(invalid_query(
                "END must be followed by CASE in a procedural CASE statement.",
            ));
        }
        self.at += 1;
        self.consume_optional_semicolon();
        Ok(ScriptItem::CaseBlock {
            expression,
            branches,
            otherwise: Some(otherwise),
        })
    }

    fn parse_if(&mut self) -> Res<ScriptItem> {
        let if_index = self.at;
        self.at += 1;
        let then = self.find_control("THEN")?;
        let condition = jtrim(&text_3(&self.tokens, if_index + 1, then)).to_string();
        self.at = then + 1;
        let when_true = self.parse_block(true)?;
        let mut when_false = vec![];
        self.skip_trivia();
        if self.at < self.size() && self.tok(self.at).is_keyword("ELSE") {
            self.at += 1;
            when_false = self.parse_block(true)?;
        } else if self.at < self.size() && self.tok(self.at).upper() == "ELSEIF" {
            let at = self.at as usize;
            self.tokens[at] = Token::new(Kind::Ident, "IF", Some("IF".to_string()));
            return Ok(ScriptItem::IfBlock {
                condition,
                when_true,
                when_false: vec![self.parse_if()?],
            });
        }
        self.skip_trivia();
        if self.at >= self.size() || !self.tok(self.at).is_keyword("END") {
            return Err(invalid_query("IF statement requires END IF."));
        }
        self.at += 1;
        self.skip_trivia();
        if self.at >= self.size() || !self.tok(self.at).is_keyword("IF") {
            return Err(invalid_query(
                "END must be followed by IF in a procedural IF statement.",
            ));
        }
        self.at += 1;
        self.skip_trivia();
        if self.at < self.size() && self.tok(self.at).is_punct(";") {
            self.at += 1;
        }
        Ok(ScriptItem::IfBlock {
            condition,
            when_true,
            when_false,
        })
    }

    fn find_control(&mut self, keyword: &str) -> Res<i32> {
        let mut depth = 0;
        let mut case_depth = 0;
        for i in self.at..self.size() {
            let token = self.tok(i);
            if token.is_punct("(") {
                depth += 1;
            } else if token.is_punct(")") {
                depth -= 1;
            } else if token.is_keyword("CASE") {
                case_depth += 1;
            } else if token.is_keyword("END") && case_depth > 0 {
                case_depth -= 1;
            } else if depth == 0 && case_depth == 0 && token.is_keyword(keyword) {
                return Ok(i);
            }
        }
        Err(invalid_query("IF statement requires THEN."))
    }

    fn control_at(&mut self, index: i32) -> bool {
        let token = self.tok(index);
        token.is_keyword("ELSE")
            || token.is_keyword("END")
            || token.is_keyword("WHEN")
            || token.is_keyword("UNTIL")
            || token.upper() == "ELSEIF"
    }

    fn skip_trivia(&mut self) {
        while self.at < self.size() && matches!(self.tok(self.at).kind, Kind::Space | Kind::Raw) {
            self.at += 1;
        }
    }
}

pub(crate) fn text_3(tokens: &[Tok], from: i32, to: i32) -> String {
    let mut result = String::new();
    for i in from..to {
        result.push_str(&tokens[i as usize].text);
    }
    result
}

pub(crate) fn tables_with(
    current: &IndexSet<TableRef>,
    additional: &IndexSet<TableRef>,
) -> IndexSet<TableRef> {
    let mut all = current.clone();
    all.extend(additional.iter().cloned());
    all
}

pub(crate) fn information_schema_with(
    current: &IndexSet<InfoRef>,
    additional: &IndexSet<InfoRef>,
) -> IndexSet<InfoRef> {
    let mut all = current.clone();
    all.extend(additional.iter().cloned());
    all
}

#[derive(Debug, Clone)]
pub(crate) struct TemporaryDeclaration {
    pub(crate) significant: Vec<Tok>,
    pub(crate) object: i32,
    pub(crate) name: i32,
    pub(crate) or_replace: bool,
    pub(crate) if_not_exists: bool,
}

pub(crate) fn temporary_declaration(
    sql: &str,
    object_name: &str,
) -> Res<Option<TemporaryDeclaration>> {
    let significant = significant_1(&Lexer::new(sql).tokenize()?);
    if significant.is_empty() || !significant[0].is_keyword("CREATE") {
        return Ok(None);
    }
    let size = significant.len();
    let mut at = 1;
    let or_replace = at + 1 < size
        && significant[at].is_keyword("OR")
        && significant[at + 1].is_keyword("REPLACE");
    if or_replace {
        at += 2;
    }
    if at >= size
        || !(significant[at].is_keyword("TEMP") || significant[at].is_keyword("TEMPORARY"))
    {
        return Ok(None);
    }
    at += 1;
    if at >= size || !significant[at].is_keyword(object_name) {
        return Ok(None);
    }
    at += 1;
    let if_not_exists = at + 2 < size
        && significant[at].is_keyword("IF")
        && significant[at + 1].is_keyword("NOT")
        && significant[at + 2].is_keyword("EXISTS");
    if if_not_exists {
        at += 3;
    }
    if at < size && significant[at].is_keyword("OR") {
        return Err(invalid_query("Syntax error: Unexpected keyword OR"));
    }
    if at >= size {
        return Ok(None);
    }
    Ok(Some(TemporaryDeclaration {
        significant,
        object: at as i32 - 1,
        name: at as i32,
        or_replace,
        if_not_exists,
    }))
}

pub(crate) fn temporary_function(sql: &str) -> Res<bool> {
    Ok(temporary_declaration(sql, "FUNCTION")?.is_some())
}

pub(crate) fn temporary_function_definition(sql: &str) -> Res<Option<TemporaryFunctionDefinition>> {
    let Some(declaration) = temporary_declaration(sql, "FUNCTION")? else {
        return Ok(None);
    };
    if declaration.or_replace || declaration.if_not_exists {
        return Err(invalid_query(
            "Clauses such as IF NOT EXISTS are not yet supported with CREATE TEMP FUNCTION",
        ));
    }
    let name = &declaration.significant[declaration.name as usize];
    Ok(Some(TemporaryFunctionDefinition {
        name: name.identifier_text().to_string(),
        or_replace: declaration.or_replace,
        if_not_exists: declaration.if_not_exists,
    }))
}

#[derive(Debug, Clone)]
pub(crate) struct TemporaryTableTranslation {
    pub(crate) name: String,
    pub(crate) translation: Translation,
    pub(crate) declared_fields: Vec<TableFieldSchema>,
    pub(crate) query_sql: Option<String>,
}

pub(crate) fn temporary_table(sql: &str) -> Res<bool> {
    Ok(temporary_declaration(sql, "TABLE")?.is_some())
}

pub(crate) fn validate_temporary_function_declaration_5(
    sql: &str,
    project_id: &str,
    default_dataset_id: Option<&str>,
    parameters: &QueryParameters,
    temporary_tables: &[String],
) -> Res<()> {
    validate_temporary_function_declaration_6(
        sql,
        project_id,
        project_id,
        default_dataset_id,
        parameters,
        temporary_tables,
    )
}

pub(crate) fn validate_temporary_function_declaration_6(
    sql: &str,
    project_id: &str,
    job_project_id: &str,
    default_dataset_id: Option<&str>,
    parameters: &QueryParameters,
    temporary_tables: &[String],
) -> Res<()> {
    if temporary_function(sql)? {
        translate_temporary_function_7(
            sql,
            project_id,
            job_project_id,
            default_dataset_id,
            parameters,
            &temporary_tables.iter().cloned().collect(),
            &IndexSet::new(),
        )?;
    }
    Ok(())
}

pub(crate) fn temporary_function_tables(
    sql: &str,
    project_id: &str,
    job_project_id: &str,
    default_dataset_id: Option<&str>,
    parameters: &QueryParameters,
    temporary_tables: &[String],
) -> Res<Vec<TableRef>> {
    if !temporary_function(sql)? {
        return Ok(vec![]);
    }
    Ok(translate_temporary_function_7(
        sql,
        project_id,
        job_project_id,
        default_dataset_id,
        parameters,
        &temporary_tables.iter().cloned().collect(),
        &IndexSet::new(),
    )?
    .tables
    .into_iter()
    .collect())
}

pub(crate) fn declared_temporary_table(sql: &str) -> Res<Option<String>> {
    Ok(temporary_table_definition(sql)?.map(|definition| definition.name))
}

pub(crate) fn temporary_table_definition(sql: &str) -> Res<Option<TemporaryTableDefinition>> {
    let Some(declaration) = temporary_declaration(sql, "TABLE")? else {
        return Ok(None);
    };
    if declaration.or_replace && declaration.if_not_exists {
        return Err(invalid_query(
            "CREATE TEMP TABLE cannot combine OR REPLACE and IF NOT EXISTS",
        ));
    }
    let parameters = QueryParameters::none();
    let mut translator = Translator::new(Some(""), Some(""), None, &parameters, IndexSet::new());
    translator.tokens = Lexer::new(sql).tokenize()?;
    let significant = translator.significant_indexes();
    let path = translator.path_at(&significant, declaration.name)?;
    let Some(name) = temporary_table_name(&path.segments) else {
        return Err(invalid_query(
            "CREATE TEMP TABLE requires an unqualified name or the _SESSION qualifier.",
        ));
    };
    let size = translator.tokens.len() as i32;
    let schema_open = translator.next_significant(path.end, size);
    let schema_close = if schema_open >= 0 && translator.tokens[schema_open as usize].is_punct("(")
    {
        translator.matching_paren(schema_open)?
    } else {
        -1
    };
    let fields = if schema_close >= 0 {
        translator.column_definitions(schema_open, schema_close)?
    } else {
        vec![]
    };
    Ok(Some(TemporaryTableDefinition {
        name,
        fields,
        or_replace: declaration.or_replace,
        if_not_exists: declaration.if_not_exists,
    }))
}

pub(crate) fn dropped_temporary_table_2(
    sql: &str,
    temporary_tables: &[String],
) -> Res<Option<String>> {
    dropped_temporary_table_2b(sql, &temporary_tables.iter().cloned().collect())
}

pub(crate) fn validate_procedural_statement(
    sql: &str,
    project_id: &str,
    job_project_id: &str,
    default_dataset_id: Option<&str>,
    temporary_tables: &[String],
    parameters: &QueryParameters,
) -> Res<()> {
    let mut names: IndexSet<String> = temporary_tables.iter().cloned().collect();
    names.extend(session_table_names(sql)?);
    let validation_dataset = default_dataset_id
        .filter(|d| !jis_blank(d))
        .unwrap_or("_floci_validation");
    if temporary_function(sql)? {
        translate_temporary_function_7(
            sql,
            project_id,
            job_project_id,
            Some(validation_dataset),
            parameters,
            &names,
            &IndexSet::new(),
        )?;
        return Ok(());
    }
    if temporary_table(sql)? {
        translate_temporary_table_8(
            sql,
            project_id,
            job_project_id,
            Some(validation_dataset),
            parameters,
            &names,
            &no_columns,
            &no_fields,
        )?;
        return Ok(());
    }
    let statement = parse_statement_5(
        sql,
        project_id,
        job_project_id,
        Some(validation_dataset),
        &names.iter().cloned().collect::<Vec<_>>(),
    )?;
    if statement.kind == StatementKind::Query {
        translate_with_temporary_tables_6(
            sql,
            project_id,
            job_project_id,
            Some(validation_dataset),
            parameters,
            &names,
        )?;
    }
    Ok(())
}

pub(crate) fn session_table_names(sql: &str) -> Res<IndexSet<String>> {
    let tokens = significant_1(&Lexer::new(sql).tokenize()?);
    let mut names = IndexSet::new();
    let mut i = 0;
    while i + 2 < tokens.len() {
        if matches!(tokens[i].kind, Kind::Ident | Kind::Qident)
            && equals_ignore_case(tokens[i].identifier_text(), "_SESSION")
            && tokens[i + 1].is_punct(".")
            && matches!(tokens[i + 2].kind, Kind::Ident | Kind::Qident)
        {
            names.insert(tokens[i + 2].identifier_text().to_string());
        }
        i += 1;
    }
    Ok(names)
}

pub(crate) fn temporary_dml_target(sql: &str, temporary_tables: &[String]) -> Res<Option<String>> {
    let names: IndexSet<String> = temporary_tables.iter().cloned().collect();
    let parameters = QueryParameters::none();
    let mut translator = Translator::new(Some(""), Some(""), None, &parameters, names.clone());
    translator.prepare(Some(sql))?;
    let significant = translator.significant_indexes();
    if significant.is_empty() {
        return Ok(None);
    }
    let first = translator.tokens[significant[0] as usize].upper();
    if !["INSERT", "UPDATE", "DELETE", "MERGE"].contains(&first.as_str()) {
        return Ok(None);
    }
    let mut at = 1;
    if (at as usize) < significant.len()
        && ((first == "INSERT" || first == "MERGE")
            && translator.keyword_at(&significant, at, "INTO")
            || first == "DELETE" && translator.keyword_at(&significant, at, "FROM"))
    {
        at += 1;
    }
    let path = translator.path_at(&significant, at)?;
    Ok(temporary_table_name(&path.segments).filter(|name| names.contains(name)))
}

pub(crate) fn temporary_truncate_target(
    sql: &str,
    temporary_tables: &[String],
) -> Res<Option<String>> {
    let names: IndexSet<String> = temporary_tables.iter().cloned().collect();
    let parameters = QueryParameters::none();
    let mut translator = Translator::new(Some(""), Some(""), None, &parameters, names.clone());
    translator.prepare(Some(sql))?;
    let significant = translator.significant_indexes();
    if significant.len() < 3
        || !translator.keyword_at(&significant, 0, "TRUNCATE")
        || !translator.keyword_at(&significant, 1, "TABLE")
    {
        return Ok(None);
    }
    let path = translator.path_at(&significant, 2)?;
    Ok(temporary_table_name(&path.segments).filter(|name| names.contains(name)))
}

#[expect(clippy::too_many_arguments)]
pub(crate) fn translate_temporary_table_8(
    sql: &str,
    project_id: &str,
    job_project_id: &str,
    default_dataset_id: Option<&str>,
    parameters: &QueryParameters,
    temporary_tables: &IndexSet<String>,
    columns_of: &Fn1<'_, TableRef, IndexSet<String>>,
    fields_of: &Fn1<'_, TableRef, Vec<TableFieldSchema>>,
) -> Res<TemporaryTableTranslation> {
    translate_temporary_table_9(
        sql,
        project_id,
        job_project_id,
        default_dataset_id,
        parameters,
        temporary_tables,
        columns_of,
        fields_of,
        &IndexMap::new(),
    )
}

fn duck_type_of(field: &TableFieldSchema) -> String {
    duck_type(&serde_json::to_value(field).expect("TableFieldSchema serializes to JSON"))
}

#[expect(clippy::too_many_arguments)]
pub(crate) fn translate_temporary_table_9(
    sql: &str,
    project_id: &str,
    job_project_id: &str,
    default_dataset_id: Option<&str>,
    parameters: &QueryParameters,
    temporary_tables: &IndexSet<String>,
    columns_of: &Fn1<'_, TableRef, IndexSet<String>>,
    fields_of: &Fn1<'_, TableRef, Vec<TableFieldSchema>>,
    numeric_function_parameters: &IndexMap<String, Vec<bool>>,
) -> Res<TemporaryTableTranslation> {
    let mut translator = Translator::new(
        Some(project_id),
        Some(job_project_id),
        default_dataset_id,
        parameters,
        IndexSet::new(),
    );
    translator.tokens = Lexer::new(sql).tokenize()?;
    let significant = translator.significant_indexes();
    let declaration =
        temporary_declaration(sql, "TABLE")?.expect("a temporary table has a declaration");
    let path = translator.path_at(&significant, declaration.name)?;
    let Some(name) = temporary_table_name(&path.segments) else {
        return Err(invalid_query(
            "CREATE TEMP TABLE requires an unqualified name or the _SESSION qualifier.",
        ));
    };
    let size = translator.tokens.len() as i32;
    let schema_open = translator.next_significant(path.end, size);
    let schema_close = if schema_open >= 0 && translator.tokens[schema_open as usize].is_punct("(")
    {
        translator.matching_paren(schema_open)?
    } else {
        -1
    };
    let fields = if schema_close >= 0 {
        translator.column_definitions(schema_open, schema_close)?
    } else {
        vec![]
    };
    let as_index = translator.top_level_keyword(path.end, size, "AS");
    if fields.is_empty() && as_index < 0 {
        return Err(invalid_query(
            "CREATE TEMP TABLE needs a column list or AS followed by a query.",
        ));
    }
    let mut translated = format!(
        "CREATE {}TEMP TABLE {}{}",
        if declaration.or_replace {
            "OR REPLACE "
        } else {
            ""
        },
        if declaration.if_not_exists {
            "IF NOT EXISTS "
        } else {
            ""
        },
        quote_ident(&name)
    );
    if !fields.is_empty() {
        translated.push_str(" (");
        for (i, field) in fields.iter().enumerate() {
            if i > 0 {
                translated.push_str(", ");
            }
            translated.push_str(&quote_ident(
                field
                    .name
                    .as_deref()
                    .expect("a column definition has a name"),
            ));
            translated.push(' ');
            translated.push_str(&duck_type_of(field));
            if field.mode.as_deref() == Some("REQUIRED") {
                translated.push_str(" NOT NULL");
            }
        }
        translated.push(')');
    }
    if as_index < 0 {
        return Ok(TemporaryTableTranslation {
            name,
            translation: Translation::new(translated, IndexSet::new(), IndexSet::new(), false),
            declared_fields: fields,
            query_sql: None,
        });
    }
    let mut query_start = translator.next_significant(as_index + 1, size);
    if query_start < 0 {
        return Err(invalid_query(
            "CREATE TEMP TABLE requires a query after AS.",
        ));
    }
    let mut query_end = size;
    if translator.tokens[query_start as usize].is_punct("(") {
        let close = translator.matching_paren(query_start)?;
        if translator.next_significant(close + 1, size) >= 0 {
            return Err(invalid_query(
                "Syntax error: Unexpected tokens after CREATE TEMP TABLE query.",
            ));
        }
        query_start += 1;
        query_end = close;
    }
    let query_text = translator.text_2(query_start, query_end);
    let query = translate_with_temporary_tables_9(
        &query_text,
        project_id,
        job_project_id,
        default_dataset_id,
        parameters,
        temporary_tables,
        columns_of,
        fields_of,
        numeric_function_parameters,
    )?;
    if fields.is_empty() {
        translated.push_str(" AS (");
        translated.push_str(&query.sql);
        translated.push(')');
    } else {
        translated.push_str(";\nINSERT INTO ");
        translated.push_str(&quote_ident(&name));
        translated.push(' ');
        translated.push_str(&query.sql);
    }
    let query_sql = fields.is_empty().then(|| query.sql.clone());
    Ok(TemporaryTableTranslation {
        name,
        translation: Translation::new(
            translated,
            query.tables,
            query.information_schema,
            query.needs_unicode_case_fold,
        ),
        declared_fields: fields,
        query_sql,
    })
}

pub(crate) fn dropped_temporary_table_2b(
    sql: &str,
    temporary_tables: &IndexSet<String>,
) -> Res<Option<String>> {
    Ok(temporary_table_drop(sql)?
        .filter(|drop| temporary_tables.contains(&drop.name))
        .map(|drop| drop.name))
}

pub(crate) fn temporary_table_drop(sql: &str) -> Res<Option<TemporaryTableDrop>> {
    let parameters = QueryParameters::none();
    let mut translator = Translator::new(Some(""), Some(""), None, &parameters, IndexSet::new());
    translator.tokens = Lexer::new(sql).tokenize()?;
    let significant = translator.significant_indexes();
    if significant.len() < 3
        || !translator.tokens[significant[0] as usize].is_keyword("DROP")
        || !translator.tokens[significant[1] as usize].is_keyword("TABLE")
    {
        return Ok(None);
    }
    let mut at: i32 = 2;
    let if_exists = ((at + 2) as usize) < significant.len()
        && translator.keyword_at(&significant, at, "IF")
        && translator.keyword_at(&significant, at + 1, "EXISTS");
    if if_exists {
        at += 2;
    }
    let path = translator.path_at(&significant, at)?;
    let size = translator.tokens.len() as i32;
    if translator.next_significant(path.end, size) >= 0 {
        return Ok(None);
    }
    let Some(name) = temporary_table_name(&path.segments) else {
        return Ok(None);
    };
    let session_qualified =
        path.segments.len() == 2 && equals_ignore_case(&path.segments[0], "_SESSION");
    Ok(Some(TemporaryTableDrop {
        name,
        if_exists,
        session_qualified,
    }))
}

pub(crate) fn temporary_table_name(segments: &[String]) -> Option<String> {
    if segments.len() == 1 {
        return Some(segments[0].clone());
    }
    (segments.len() == 2 && equals_ignore_case(&segments[0], "_SESSION"))
        .then(|| segments[1].clone())
}

pub(crate) fn translate_temporary_function_7(
    sql: &str,
    project_id: &str,
    job_project_id: &str,
    default_dataset_id: Option<&str>,
    parameters: &QueryParameters,
    temporary_tables: &IndexSet<String>,
    temporary_functions: &IndexSet<String>,
) -> Res<Translation> {
    translate_temporary_function_9(
        sql,
        project_id,
        job_project_id,
        default_dataset_id,
        parameters,
        temporary_tables,
        temporary_functions,
        &IndexMap::new(),
        &no_fields,
    )
}

#[expect(clippy::too_many_arguments)]
pub(crate) fn translate_temporary_function_9(
    sql: &str,
    project_id: &str,
    job_project_id: &str,
    default_dataset_id: Option<&str>,
    parameters: &QueryParameters,
    temporary_tables: &IndexSet<String>,
    temporary_functions: &IndexSet<String>,
    numeric_function_parameters: &IndexMap<String, Vec<bool>>,
    fields_of: &Fn1<'_, TableRef, Vec<TableFieldSchema>>,
) -> Res<Translation> {
    let mut translator = Translator::new(
        Some(project_id),
        Some(job_project_id),
        default_dataset_id,
        parameters,
        temporary_tables.clone(),
    );
    translator.numeric_function_parameters = numeric_function_parameters.clone();
    translator.fields_of = fields_of;
    translator.tokens = Lexer::new(sql).tokenize()?;
    let significant = translator.significant_indexes();
    let Some(declaration) = temporary_declaration(sql, "FUNCTION")? else {
        return Err(invalid_query(
            "CREATE TEMP FUNCTION requires a name, parameters and AS expression.",
        ));
    };
    let size = translator.tokens.len() as i32;
    let name = significant[declaration.name as usize];
    let function = translator.tokens[name as usize].clone();
    if function.kind != Kind::Ident && function.kind != Kind::Qident {
        return Err(invalid_query(
            "CREATE TEMP FUNCTION requires a function name.",
        ));
    }
    let open = translator.next_significant(name + 1, size);
    if open < 0 || !translator.tokens[open as usize].is_punct("(") {
        return Err(invalid_query(
            "CREATE TEMP FUNCTION requires a parameter list.",
        ));
    }
    let close = translator.matching_paren(open)?;
    let mut as_index = translator.next_significant(close + 1, size);
    while as_index >= 0 && !translator.tokens[as_index as usize].is_keyword("AS") {
        as_index = translator.next_significant(as_index + 1, size);
    }
    if as_index < 0 {
        return Err(invalid_query(
            "CREATE TEMP FUNCTION requires AS followed by an expression.",
        ));
    }
    let body_open = translator.next_significant(as_index + 1, size);
    if body_open < 0 || !translator.tokens[body_open as usize].is_punct("(") {
        return Err(invalid_query(
            "CREATE TEMP FUNCTION requires an expression in parentheses.",
        ));
    }
    let body_close = translator.matching_paren(body_open)?;
    if translator.next_significant(body_close + 1, size) >= 0 {
        return Err(invalid_query(
            "Syntax error: Unexpected tokens after CREATE TEMP FUNCTION expression.",
        ));
    }
    let body = translator.text_2(body_open + 1, body_close);
    reject_query_body(&body)?;
    let arguments = split_arguments(&translator.tokens, open + 1, close);
    let returns = translator.next_significant(close + 1, as_index);
    let return_type = if returns >= 0 && translator.tokens[returns as usize].is_keyword("RETURNS") {
        Some(translate_type(
            &translator.significant_2(returns + 1, as_index),
        )?)
    } else {
        None
    };
    let mut macro_ = format!(
        "CREATE {}TEMP MACRO {}{}(",
        if declaration.or_replace {
            "OR REPLACE "
        } else {
            ""
        },
        if declaration.if_not_exists {
            "IF NOT EXISTS "
        } else {
            ""
        },
        quote_ident(function.identifier_text())
    );
    let mut parameter_references: IndexMap<String, String> = IndexMap::new();
    let mut numeric_parameters: IndexSet<String> = IndexSet::new();
    let mut parameter_values: Vec<String> = Vec::new();
    let mut parameter_names: Vec<String> = Vec::new();
    for (i, argument) in arguments.iter().enumerate() {
        if argument.is_empty()
            || (argument[0].kind != Kind::Ident && argument[0].kind != Kind::Qident)
        {
            return Err(invalid_query(format!(
                "CREATE TEMP FUNCTION parameter {} requires a name.",
                i + 1
            )));
        }
        if i > 0 {
            macro_.push_str(", ");
        }
        let parameter_alias = format!("_floci_udf_arg_{i}");
        let quoted_parameter_alias = quote_ident(&parameter_alias);
        macro_.push_str(&quoted_parameter_alias);
        let any_type =
            argument.len() == 3 && argument[1].is_keyword("ANY") && argument[2].is_keyword("TYPE");
        if argument.len() < 2 {
            return Err(invalid_query(format!(
                "CREATE TEMP FUNCTION parameter {} requires a type.",
                i + 1
            )));
        }
        let reference = if any_type {
            quoted_parameter_alias.clone()
        } else {
            format!(
                "CAST({quoted_parameter_alias} AS {})",
                translate_type(&argument[1..])?
            )
        };
        let parameter_name = jlower(argument[0].identifier_text());
        parameter_references.insert(parameter_name.clone(), reference.clone());
        if numeric_parameter(Some(&reference)) {
            numeric_parameters.insert(parameter_name);
        }
        parameter_values.push(reference);
        parameter_names.push(quote_ident(argument[0].identifier_text()));
    }
    translator.scalar_udf_parameter_aliases = parameter_references;
    translator.numeric_udf_parameters = numeric_parameters.clone();
    let mut expression = translator.translate_expression(&body)?;
    let relation_binding = translator.scalar_udf_named_table_source
        || references_temporary_function_with_concat(&body, temporary_functions)?;
    if relation_binding {
        translator = Translator::new(
            Some(project_id),
            Some(project_id),
            default_dataset_id,
            parameters,
            temporary_tables.clone(),
        );
        translator.numeric_udf_parameters = numeric_parameters;
        translator.numeric_function_parameters = numeric_function_parameters.clone();
        translator.fields_of = fields_of;
        expression = translator.translate_expression(&body)?;
    }
    let mut typed_expression = match &return_type {
        None => expression.sql.clone(),
        Some(return_type) => format!("CAST(({}) AS {return_type})", expression.sql),
    };
    if relation_binding && !parameter_values.is_empty() {
        typed_expression = format!(
            "SELECT ({typed_expression}) FROM (VALUES ({})) AS {}({})",
            parameter_values.join(", "),
            quote_ident("_floci_udf_parameters"),
            parameter_names.join(", ")
        );
    }
    macro_.push_str(") AS (");
    macro_.push_str(&typed_expression);
    macro_.push(')');
    Ok(Translation::new(
        macro_,
        expression.tables,
        expression.information_schema,
        expression.needs_unicode_case_fold,
    ))
}

pub(crate) fn reject_query_body(body: &str) -> Res<()> {
    let tokens = significant_1(&Lexer::new(body).tokenize()?);
    if tokens.is_empty() || !(tokens[0].is_keyword("SELECT") || tokens[0].is_keyword("WITH")) {
        return Ok(());
    }
    Err(invalid_query(
        "The body of each CREATE FUNCTION statement is an expression, not a query; to use a query as an expression, the query must be wrapped with additional parentheses to make it a scalar subquery expression",
    ))
}

pub(crate) fn references_temporary_function_with_concat(
    body: &str,
    temporary_functions: &IndexSet<String>,
) -> Res<bool> {
    if temporary_functions.is_empty() {
        return Ok(false);
    }
    let body_tokens = significant_1(&Lexer::new(body).tokenize()?);
    let mut contains_concat = false;
    for index in 0..body_tokens.len() {
        let token = &body_tokens[index];
        if matches!(token.kind, Kind::Ident | Kind::Qident)
            && equals_ignore_case(token.identifier_text(), "CONCAT")
        {
            let next = index + 1;
            if next < body_tokens.len() && body_tokens[next].is_punct("(") {
                contains_concat = true;
                break;
            }
        }
    }
    if !contains_concat {
        return Ok(false);
    }
    let mut index = 0;
    while index + 1 < body_tokens.len() {
        let token = &body_tokens[index];
        if matches!(token.kind, Kind::Ident | Kind::Qident)
            && temporary_functions.contains(&jlower(token.identifier_text()))
            && body_tokens[index + 1].is_punct("(")
        {
            return Ok(true);
        }
        index += 1;
    }
    Ok(false)
}

impl<'a> Translator<'a> {
    pub(crate) fn translate_expression(&mut self, expression: &str) -> Res<Translation> {
        if jis_blank(expression) {
            return Err(invalid_query(
                "CREATE TEMP FUNCTION expression cannot be empty.",
            ));
        }
        self.scalar_udf_body = true;
        self.tokens = Lexer::new(expression).tokenize()?;
        self.reject_scripts()?;
        self.collect_cte_names()?;
        self.type_decimal_literals()?;
        self.cast_numeric_averages()?;
        self.rewrite_typed_array_literals()?;
        self.rewrite_array_subscripts()?;
        self.rewrite_select_as_struct()?;
        self.rewrite_indexed_struct_wildcards()?;
        self.rewrite_pivot_syntax()?;
        self.quote_implicit_select_aliases();
        self.expand_having_struct_alias_fields()?;
        self.quote_offset_identifiers();
        self.parenthesize_interval_values();
        let size = self.tokens.len() as i32;
        let sql = self.render_short_circuit_logical(0, size)?;
        Ok(Translation::new(
            sql,
            self.tables.clone(),
            self.information_schema.clone(),
            self.needs_unicode_case_fold,
        ))
    }

    pub(crate) fn render_short_circuit_logical(&mut self, start: i32, end: i32) -> Res<String> {
        if self.is_query(start, end)? {
            return Ok(jtrim(&self.render(start, end)?).to_string());
        }
        let or = self.root_logical_operator(start, end, "OR");
        if or >= 0 {
            let left = self.render_short_circuit_logical(start, or)?;
            let right = self.render_short_circuit_logical(or + 1, end)?;
            return Ok(format!(
                "CASE ({left}) WHEN TRUE THEN TRUE WHEN FALSE THEN ({right}) ELSE CASE ({right}) WHEN TRUE THEN TRUE ELSE NULL END END"
            ));
        }
        let and = self.root_logical_operator(start, end, "AND");
        if and >= 0 {
            let left = self.render_short_circuit_logical(start, and)?;
            let right = self.render_short_circuit_logical(and + 1, end)?;
            return Ok(format!(
                "CASE ({left}) WHEN FALSE THEN FALSE WHEN TRUE THEN ({right}) ELSE CASE ({right}) WHEN FALSE THEN FALSE ELSE NULL END END"
            ));
        }
        let first = self.next_significant(start, end);
        let last = self.previous_significant(end - 1);
        if first >= 0
            && last >= first
            && self.tokens[first as usize].is_punct("(")
            && self.matching_paren(first)? == last
        {
            return Ok(format!(
                "({})",
                self.render_short_circuit_logical(first + 1, last)?
            ));
        }
        Ok(jtrim(&self.render(start, end)?).to_string())
    }

    pub(crate) fn root_logical_operator(&mut self, start: i32, end: i32, operator: &str) -> i32 {
        let mut parentheses = 0;
        let mut brackets = 0;
        let mut case_depth = 0;
        let mut pending_between = 0;
        let mut found = -1;
        for i in start..end {
            let token = &self.tokens[i as usize];
            if token.kind == Kind::Space {
                continue;
            }
            if token.is_punct("(") {
                parentheses += 1;
                continue;
            }
            if token.is_punct(")") {
                parentheses -= 1;
                continue;
            }
            if token.is_punct("[") {
                brackets += 1;
                continue;
            }
            if token.is_punct("]") {
                brackets -= 1;
                continue;
            }
            if parentheses != 0 || brackets != 0 {
                continue;
            }
            if token.is_keyword("CASE") {
                case_depth += 1;
                continue;
            }
            if token.is_keyword("END") && case_depth > 0 {
                case_depth -= 1;
                continue;
            }
            if case_depth != 0 {
                continue;
            }
            if token.is_keyword("BETWEEN") {
                pending_between += 1;
                continue;
            }
            if token.is_keyword("AND") && pending_between > 0 {
                pending_between -= 1;
                continue;
            }
            if token.is_keyword(operator) {
                found = i;
            }
        }
        found
    }
}

pub(crate) fn split_script(sql: Option<&str>) -> Res<Vec<String>> {
    let Some(sql) = sql.filter(|s| !jis_blank(s)) else {
        return Ok(vec![]);
    };
    let mut statements = Vec::new();
    let mut current = String::new();
    let mut parentheses = 0;
    let mut has_significant_token = false;
    for token in Lexer::new(sql).tokenize()? {
        if token.is_punct("(") {
            parentheses += 1;
        } else if token.is_punct(")") {
            parentheses -= 1;
        }
        if token.is_punct(";") && parentheses == 0 {
            if !has_significant_token {
                return Err(invalid_query(
                    "Empty statements are not allowed in a multi-statement query.",
                ));
            }
            statements.push(jtrim(&current).to_string());
            current.clear();
            has_significant_token = false;
        } else {
            current.push_str(&token.text);
            if token.kind != Kind::Space && token.kind != Kind::Raw {
                has_significant_token = true;
            }
        }
    }
    if has_significant_token {
        statements.push(jtrim(&current).to_string());
    }
    Ok(statements)
}

pub(crate) fn numeric_parameter_positions(sql: &str) -> Res<Vec<bool>> {
    let tokens = Lexer::new(sql).tokenize()?;
    let size = tokens.len() as i32;
    let mut function = -1;
    let mut i = 0;
    while i < size && function < 0 {
        if tokens[i as usize].is_keyword("FUNCTION") {
            function = i;
        }
        i += 1;
    }
    let mut open = -1;
    let mut i = function + 1;
    while function >= 0 && i < size && open < 0 {
        if tokens[i as usize].is_punct("(") {
            open = i;
        }
        i += 1;
    }
    let mut close = -1;
    let mut depth = 0;
    let mut i = open;
    while open >= 0 && i < size && close < 0 {
        if tokens[i as usize].is_punct("(") {
            depth += 1;
        } else if tokens[i as usize].is_punct(")") {
            depth -= 1;
            if depth == 0 {
                close = i;
            }
        }
        i += 1;
    }
    if close < 0 {
        return Ok(vec![]);
    }
    Ok(split_arguments(&tokens, open + 1, close)
        .iter()
        .map(|argument| {
            argument.len() >= 2 && NUMERIC_TYPE_NAMES.contains(argument[1].upper().as_str())
        })
        .collect())
}

pub(crate) fn split_arguments(tokens: &[Tok], from: i32, to: i32) -> Vec<Vec<Tok>> {
    let mut arguments = Vec::new();
    let mut current: Vec<Tok> = Vec::new();
    let mut parentheses = 0;
    let mut angle_brackets = 0;
    for i in from..to {
        let token = &tokens[i as usize];
        if token.is_punct("(") {
            parentheses += 1;
        } else if token.is_punct(")") {
            parentheses -= 1;
        } else if token.is_punct("<") {
            angle_brackets += 1;
        } else if token.is_punct(">") {
            angle_brackets -= 1;
        } else if token.is_punct(">>") {
            angle_brackets -= 2;
        }
        if token.is_punct(",") && parentheses == 0 && angle_brackets == 0 {
            arguments.push(significant_1(&current));
            current.clear();
        } else {
            current.push(token.clone());
        }
    }
    if !current.is_empty() {
        arguments.push(significant_1(&current));
    }
    arguments
}

pub(crate) fn significant_1(tokens: &[Tok]) -> Vec<Tok> {
    tokens
        .iter()
        .filter(|token| token.kind != Kind::Space && token.kind != Kind::Raw)
        .cloned()
        .collect()
}

impl<'a> Translator<'a> {
    pub(crate) fn rewrite_pivot_syntax(&mut self) -> Res<()> {
        let mut pivot: i32 = 0;
        while pivot < self.tokens.len() as i32 {
            if self.tokens[pivot as usize].upper() != "PIVOT" {
                pivot += 1;
                continue;
            }
            let size = self.tokens.len() as i32;
            let open = self.next_significant(pivot + 1, size);
            if open < 0 || !self.tokens[open as usize].is_punct("(") {
                pivot += 1;
                continue;
            }
            let close = self.matching_paren(open)?;
            let for_index = self.top_level_keyword(open + 1, close, "FOR");
            let in_index = if for_index < 0 {
                -1
            } else {
                self.top_level_keyword(for_index + 1, close, "IN")
            };
            if for_index < 0 || in_index < 0 {
                pivot += 1;
                continue;
            }
            let source = self.pivot_source_start(pivot);
            if source < 0 || source >= pivot {
                pivot += 1;
                continue;
            }
            let preserve_source_tokens = self.tokens[source as usize].is_punct("(");
            let source_tokens: Vec<Tok> = if preserve_source_tokens {
                self.tokens[source as usize..pivot as usize].to_vec()
            } else {
                vec![]
            };
            let source_sql = if preserve_source_tokens {
                None
            } else {
                Some(self.render_pivot_source(source, pivot)?)
            };
            let column = jtrim(&self.render(for_index + 1, in_index)?).to_string();
            let aggregate = jtrim(&self.render(open + 1, for_index)?).to_string();
            let values = jtrim(&self.render(in_index, close)?).to_string();
            let mut replacement: Vec<Tok> = vec![Token::new(Kind::Punct, "(", None)];
            let renames = self.pivot_column_renames(open, for_index, in_index, close)?;
            if let Some(renames) = &renames {
                replacement.push(Token::raw(format!("SELECT * RENAME ({renames}) FROM")));
                replacement.push(Token::new(Kind::Punct, "(", None));
            }
            match &source_sql {
                None => {
                    replacement.push(Token::raw("PIVOT "));
                    replacement.extend(source_tokens);
                    replacement.push(Token::raw(format!(
                        " ON {column} {values} USING {aggregate}"
                    )));
                }
                Some(source_sql) => {
                    replacement.push(Token::raw(format!(
                        "PIVOT {source_sql} ON {column} {values} USING {aggregate}"
                    )));
                }
            }
            if renames.is_some() {
                replacement.push(Token::new(Kind::Punct, ")", None));
            }
            replacement.push(Token::new(Kind::Punct, ")", None));
            let replacement_len = replacement.len() as i32;
            self.tokens
                .splice(source as usize..=close as usize, replacement);
            pivot = source + replacement_len - 1;
            pivot += 1;
        }
        Ok(())
    }

    pub(crate) fn pivot_column_renames(
        &mut self,
        open: i32,
        for_index: i32,
        in_index: i32,
        close: i32,
    ) -> Res<Option<String>> {
        let mut prefixes: Vec<Option<String>> = Vec::new();
        for range in self.argument_ranges(open, for_index) {
            let as_index = self.top_level_as(range[0], range[1]);
            let alias = if as_index >= 0 {
                self.next_significant(as_index + 1, range[1])
            } else {
                self.implicit_select_alias(range[0], range[1])
            };
            prefixes.push(
                (alias >= 0).then(|| self.tokens[alias as usize].identifier_text().to_string()),
            );
        }
        if prefixes.iter().all(Option::is_none) {
            return Ok(None);
        }
        let values_open = self.next_significant(in_index + 1, close);
        if values_open < 0 || !self.tokens[values_open as usize].is_punct("(") {
            return Ok(None);
        }
        let mut names: Vec<String> = Vec::new();
        let values_close = self.matching_paren(values_open)?;
        for range in self.argument_ranges(values_open, values_close) {
            let as_index = self.top_level_as(range[0], range[1]);
            let alias = if as_index >= 0 {
                self.next_significant(as_index + 1, range[1])
            } else {
                self.implicit_select_alias(range[0], range[1])
            };
            if alias >= 0 {
                names.push(self.tokens[alias as usize].identifier_text().to_string());
                continue;
            }
            let value = self.significant_2(range[0], range[1]);
            if value.len() != 1 || value[0].kind != Kind::String && value[0].kind != Kind::Number {
                return Ok(None);
            }
            names.push(if value[0].kind == Kind::String {
                value[0].val().to_string()
            } else {
                value[0].text.clone()
            });
        }
        let mut renames: Vec<String> = Vec::new();
        for prefix in prefixes.iter().flatten() {
            for name in &names {
                let duck_name = format!("{name}_{prefix}");
                let google_name = format!("{prefix}_{name}");
                if duck_name != google_name {
                    renames.push(format!(
                        "{} AS {}",
                        quote_ident(&duck_name),
                        quote_ident(&google_name)
                    ));
                }
            }
        }
        Ok((!renames.is_empty()).then(|| renames.join(", ")))
    }

    pub(crate) fn render_pivot_source(&mut self, source: i32, pivot: i32) -> Res<String> {
        let first = self.tokens[source as usize].clone();
        if first.kind != Kind::Ident && first.kind != Kind::Qident || first.is_keyword("UNNEST") {
            return Ok(jtrim(&self.render(source, pivot)?).to_string());
        }
        let mut rendered = String::new();
        let next = self.render_table_path(source, pivot, &mut rendered, &mut IndexSet::new())?;
        rendered.push_str(&self.render(next, pivot)?);
        Ok(jtrim(&rendered).to_string())
    }

    pub(crate) fn pivot_source_start(&mut self, pivot: i32) -> i32 {
        let mut depth = 0;
        let mut i = pivot - 1;
        while i >= 0 {
            let token = self.tokens[i as usize].clone();
            if token.is_punct(")") {
                depth += 1;
            } else if token.is_punct("(") {
                depth -= 1;
            } else if depth == 0
                && (token.is_keyword("FROM") || token.is_keyword("JOIN") || token.is_punct(","))
            {
                return self.next_significant(i + 1, pivot);
            }
            i -= 1;
        }
        -1
    }

    pub(crate) fn top_level_keyword(&mut self, start: i32, end: i32, keyword: &str) -> i32 {
        let mut depth = 0;
        for i in start..end {
            let token = &self.tokens[i as usize];
            if token.is_punct("(") {
                depth += 1;
            } else if token.is_punct(")") {
                depth -= 1;
            } else if depth == 0 && token.upper() == keyword {
                return i;
            }
        }
        -1
    }
}
